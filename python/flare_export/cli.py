"""Command line entry point: `python -m flare_export ...` / `flare-export ...`."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

import pandas as pd

from .groups import load_groups, sidecar_path
from .manifest import sha256_file, write_manifest
from .materialize import (
    materialize_dense,
    materialize_month_hour,
    output_is_parquet,
)
from .materialize_v2 import materialize_dense_v2, materialize_month_hour_v2
from .schema import (
    MASK_COLUMNS,
    SCHEMA_VERSION,
    SCHEMA_VERSION_V2,
    SPARSE_COLUMNS,
    SPARSE_COLUMNS_V2,
    is_text_table,
    read_table,
    write_table,
)


def _resolve_scenario(
    sparse: pd.DataFrame,
    explicit: str | None,
    prototype: str | None,
    material: str | None,
    latitude: float | None,
) -> str:
    if explicit:
        return explicit
    if "scenario_id" in sparse.columns and len(sparse):
        values = sparse["scenario_id"].dropna()
        if len(values):
            return str(values.iloc[0])
    parts = [prototype or "scenario"]
    if material:
        parts.append(material)
    if latitude is not None:
        parts.append(f"lat{latitude:g}")
    return "_".join(parts)


def _resolve_run_id(sparse: pd.DataFrame, explicit: str | None) -> str:
    if explicit:
        return explicit
    if "run_id" in sparse.columns and len(sparse):
        values = sparse["run_id"].dropna()
        if len(values):
            return str(values.iloc[0])
    return ""


def _resolve_groups_path(sparse_path: str, explicit: str | None) -> str | None:
    if explicit:
        return explicit
    candidate = sidecar_path(sparse_path)
    if candidate.exists():
        return str(candidate)
    return None


def _ensure_parent(path: str) -> None:
    parent = Path(path).resolve().parent
    parent.mkdir(parents=True, exist_ok=True)


def _load_v2_sidecars(args: argparse.Namespace, is_v2: bool):
    if not is_v2:
        return None, None, None, None
    coverage_path = args.coverage or args.sparse + ".coverage.csv"
    metadata_path = args.run_metadata or args.sparse + ".run.json"
    coverage_exists = Path(coverage_path).exists()
    metadata_exists = Path(metadata_path).exists()
    if not coverage_exists and not metadata_exists:
        return None, None, None, None
    if not coverage_exists or not metadata_exists:
        raise SystemExit("v2 coverage and run metadata sidecars must be provided together")
    with open(metadata_path, "r", encoding="utf-8") as stream:
        metadata = json.load(stream)
    files = metadata.get("files", {})
    expected = files.get("coverage_sha256")
    if expected and sha256_file(coverage_path) != expected:
        raise SystemExit("coverage sidecar SHA-256 does not match run metadata")
    if not args.sparse.lower().endswith(".parquet"):
        expected = files.get("sparse_sha256")
        if expected and sha256_file(args.sparse) != expected:
            raise SystemExit("sparse table SHA-256 does not match run metadata")
    coverage = read_table(coverage_path, kind="coverage")
    return coverage, metadata, coverage_path, metadata_path


def command_convert(args: argparse.Namespace) -> int:
    input_path = args.input
    probe = pd.read_csv(input_path, nrows=0) if is_text_table(
        input_path
    ) else pd.read_parquet(input_path, columns=None)
    columns = set(probe.columns)
    if {"group_id", "minute_of_day"}.issubset(columns):
        if {"coverage_status", "rough_coverage", "exemption_model"}.issubset(columns):
            kind = "sparse_v2"
        else:
            kind = "sparse"
    elif {"solar_azimuth_deg", "is_daylight"}.issubset(columns):
        kind = "mask"
    else:
        raise SystemExit(
            f"{input_path} is neither a sparse group-minute table nor a calendar mask"
        )
    frame = read_table(input_path, kind=kind)
    fmt = output_is_parquet(args.out, args.format)
    _ensure_parent(args.out)
    write_table(frame, args.out, fmt)
    print(f"wrote {args.out} ({len(frame)} rows, {kind}, {fmt})")
    if args.remove_source:
        source = Path(input_path).resolve()
        target = Path(args.out).resolve()
        if source == target:
            raise SystemExit("--remove-source would delete the output file")
        if not source.exists():
            raise SystemExit(f"--remove-source input disappeared: {input_path}")
        source.unlink()
        print(f"removed source {input_path}")
    return 0


def command_materialize(args: argparse.Namespace) -> int:
    probe = pd.read_csv(args.sparse, nrows=0) if is_text_table(
        args.sparse
    ) else pd.read_parquet(args.sparse, columns=None)
    is_v2 = {"coverage_status", "rough_coverage", "exemption_model"}.issubset(
        probe.columns
    )
    sparse = read_table(args.sparse, kind="sparse_v2" if is_v2 else "sparse")
    schema_version = SCHEMA_VERSION_V2 if is_v2 else SCHEMA_VERSION
    coverage, run_metadata, coverage_path, run_metadata_path = _load_v2_sidecars(args, is_v2)
    # CLI scenario metadata is an explicit override; this keeps Dense output
    # self-describing even when C# GroupMinuteOptions left metadata blank.
    if args.prototype:
        sparse["prototype"] = args.prototype
    if args.material:
        sparse["material"] = args.material
    if args.latitude is not None:
        sparse["latitude"] = args.latitude
    if args.rho_normal is not None:
        sparse["rho_normal"] = args.rho_normal
    groups_path = _resolve_groups_path(args.sparse, args.groups)
    groups = load_groups(sparse, groups_path)
    scenario_id = _resolve_scenario(
        sparse, args.scenario_id, args.prototype, args.material, args.latitude
    )
    run_id = _resolve_run_id(sparse, args.run_id)
    if run_metadata is not None:
        if sparse.empty and not args.scenario_id:
            scenario_id = str(run_metadata.get("scenario_id", scenario_id))
        if not run_id:
            run_id = str(run_metadata.get("run_id", ""))
    _ensure_parent(args.out)

    mask_path = args.calendar_mask
    mask = None
    if args.mode in ("dense", "month_hour"):
        if not mask_path:
            raise SystemExit(f"--calendar-mask is required for --mode {args.mode}")
        mask = read_table(mask_path, kind="mask")

    if args.mode == "sparse":
        frame = sparse.copy()
        frame["scenario_id"] = scenario_id
        frame = frame[SPARSE_COLUMNS_V2 if is_v2 else SPARSE_COLUMNS]
        fmt = output_is_parquet(args.out, args.format)
        write_table(frame, args.out, fmt)
        row_count = len(frame)
        time_basis = (
            int(frame["time_basis"].iloc[0]) if len(frame)
            else int((run_metadata or {}).get("time_basis", 2))
        )
    elif args.mode == "dense":
        fmt = output_is_parquet(args.out, args.format)
        if is_v2:
            row_count = materialize_dense_v2(
                sparse, groups, mask, args.out, fmt, scenario_id, run_id,
                coverage, run_metadata,
            )
        else:
            row_count = materialize_dense(
                sparse, groups, mask, args.out, fmt, scenario_id, run_id,
                resume=args.resume,
            )
        time_basis = int(mask["time_basis"].iloc[0])
    elif args.mode == "month_hour":
        if is_v2:
            frame = materialize_month_hour_v2(
                sparse, groups, mask, scenario_id, run_id, coverage, run_metadata
            )
        else:
            frame = materialize_month_hour(sparse, groups, mask, scenario_id, run_id)
        fmt = output_is_parquet(args.out, args.format)
        write_table(frame, args.out, fmt)
        row_count = len(frame)
        time_basis = int(mask["time_basis"].iloc[0])
    else:
        raise SystemExit(f"unknown mode {args.mode}")

    manifest_path = args.manifest or str(args.out) + ".manifest.json"
    payload = write_manifest(
        manifest_path,
        mode=args.mode,
        fmt=fmt,
        output_path=args.out,
        row_count=row_count,
        scenario_id=scenario_id,
        run_id=run_id,
        time_basis=time_basis,
        prototype=args.prototype,
        material=args.material,
        latitude=args.latitude,
        sparse_path=args.sparse,
        mask_path=mask_path,
        groups_path=groups_path,
        groups_table=groups,
        schema_version=schema_version,
        rule_version=(run_metadata or {}).get("rule_version"),
        coverage_path=coverage_path,
        run_metadata_path=run_metadata_path,
    )
    print(
        f"wrote {args.out} ({row_count} rows, {args.mode}, {fmt}); "
        f"manifest {manifest_path} sha256 {payload['sha256']}"
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="flare-export",
        description=(
            "Offline materialiser for Flare group-minute exports. "
            f"schema {SCHEMA_VERSION}"
        ),
    )
    subparsers = parser.add_subparsers(dest="command", required=True)

    convert = subparsers.add_parser(
        "convert", help="convert a sparse/mask CSV to Parquet (or back)"
    )
    convert.add_argument("--input", required=True, help="input .csv or .parquet")
    convert.add_argument("--out", required=True, help="output .parquet or .csv")
    convert.add_argument("--format", choices=["parquet", "csv"])
    convert.add_argument(
        "--remove-source",
        action="store_true",
        help="delete the input sparse CSV/GZ after a successful conversion",
    )
    convert.set_defaults(func=command_convert)

    materialize = subparsers.add_parser(
        "materialize", help="build dense or month-hour tables from sparse + mask"
    )
    materialize.add_argument("--sparse", required=True, help="sparse CSV/Parquet")
    materialize.add_argument(
        "--calendar-mask", help="calendar_daylight_mask_lat<lat>.csv/.parquet"
    )
    materialize.add_argument("--groups", help="group sidecar CSV (default: auto)")
    materialize.add_argument("--coverage", help="actual catalog coverage CSV (v2, default: auto)")
    materialize.add_argument("--run-metadata", help="run metadata JSON (v2, default: auto)")
    materialize.add_argument("--out", required=True, help="output table")
    materialize.add_argument(
        "--mode", choices=["sparse", "dense", "month_hour"], default="dense"
    )
    materialize.add_argument("--format", choices=["parquet", "csv"])
    materialize.add_argument("--scenario-id")
    materialize.add_argument("--run-id")
    materialize.add_argument("--prototype")
    materialize.add_argument("--material")
    materialize.add_argument("--latitude", type=float)
    materialize.add_argument("--rho-normal", type=float, dest="rho_normal")
    materialize.add_argument("--manifest", help="manifest path")
    materialize.add_argument(
        "--resume",
        action="store_true",
        help="append missing groups to an existing dense CSV",
    )
    materialize.set_defaults(func=command_materialize)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return int(args.func(args))
    except (ValueError, KeyError, FileNotFoundError) as error:
        print(f"flare-export: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())

"""Group-minute v2 dense materialisation with explicit missing coverage."""

from __future__ import annotations

from pathlib import Path
from typing import Dict

import numpy as np
import pandas as pd

from .materialize import _lookup_indices, _minute_keys, _scenario_metadata, _text
from .schema import SPARSE_COLUMNS_V2

MISSING = 1
COMPLETE = 0
NOT_APPLICABLE = 2
UNSUPPORTED = 3

_META_COLUMNS = {
    "scenario_id", "run_id", "prototype", "material", "latitude", "rho_normal",
    "group_id", "group_code", "group_name", "receptor_domain", "receptor_type",
    "group_detector_count", "date", "year", "month", "day", "hour", "minute",
    "minute_of_day", "day_of_year", "time_basis",
}
_MASK_COLUMNS = {
    "solar_altitude_deg", "solar_azimuth_deg", "is_daylight", "is_h_ge_10",
    "is_cn24_term_day",
}
_OVERLAY_COLUMNS = [
    name for name in SPARSE_COLUMNS_V2
    if name not in _META_COLUMNS and name not in _MASK_COLUMNS
]


def _unique(frame: pd.DataFrame, name: str):
    values = frame[name].dropna().unique()
    if len(values) > 1:
        raise ValueError(f"v2 requires one {name} per table, got {values.tolist()}")
    return values[0] if len(values) else None


def _float_or_nan(value) -> float:
    if value is None:
        return float("nan")
    return float(value)


def validate_v2_inputs(
    sparse: pd.DataFrame,
    mask: pd.DataFrame,
    coverage: pd.DataFrame | None = None,
    run_metadata: dict | None = None,
) -> None:
    if sparse.empty and (coverage is None or run_metadata is None):
        raise ValueError("an empty v2 sparse table requires coverage and run metadata")
    if not sparse.empty:
        _unique(sparse, "run_id")
        _unique(sparse, "scenario_id")
        _unique(sparse, "time_basis")
    _unique(mask, "time_basis")
    mask_basis = int(mask["time_basis"].iloc[0])
    if not sparse.empty and int(sparse["time_basis"].iloc[0]) != mask_basis:
        raise ValueError("sparse and mask time_basis differ")
    if run_metadata is not None:
        if run_metadata.get("schema_version") != "flare.run_metadata.v1":
            raise ValueError("unsupported run metadata schema")
        if int(run_metadata.get("time_basis", -1)) != mask_basis:
            raise ValueError("run metadata and mask time_basis differ")
        if not run_metadata.get("rule_version"):
            raise ValueError("run metadata is missing rule_version")
    if not sparse.empty:
        sparse_days = set(sparse["day_of_year"].astype(int).unique())
        mask_days = set(mask["day_of_year"].astype(int).unique())
        missing = sorted(sparse_days - mask_days)
        if missing:
            raise ValueError(f"mask is missing day_of_year values: {missing}")
    frames = [(mask, "mask")]
    if not sparse.empty:
        frames.append((sparse, "sparse"))
    if coverage is not None and not coverage.empty:
        _unique(coverage, "time_basis")
        if int(coverage["time_basis"].iloc[0]) != mask_basis:
            raise ValueError("coverage and mask time_basis differ")
        frames.append((coverage, "coverage"))
    for frame, label in frames:
        dates = pd.to_datetime(frame["date"], errors="coerce")
        expected = dates.dt.dayofyear.astype("int64").to_numpy()
        actual = frame["day_of_year"].astype("int64").to_numpy()
        if not np.array_equal(expected, actual):
            raise ValueError(f"{label} date and day_of_year disagree")


def _selection_mask(mask: pd.DataFrame, run_metadata: dict) -> np.ndarray:
    selected = np.ones(len(mask), dtype=bool)
    period = run_metadata.get("period", {})
    preset = int(period.get("preset", 0) or 0)
    if preset == 1:
        selected &= mask["is_cn24_term_day"].to_numpy(dtype=np.int64) != 0
    else:
        months = set(int(value) for value in period.get("months", []) or [])
        days = set(int(value) for value in period.get("days", []) or [])
        if months:
            selected &= mask["month"].isin(months).to_numpy()
        if days:
            selected &= mask["day"].isin(days).to_numpy()
    hours = set(int(value) for value in period.get("hours", []) or [])
    if hours:
        selected &= mask["hour"].isin(hours).to_numpy()
    min_altitude = float(period.get("min_altitude", 0.0) or 0.0)
    if bool(period.get("min_altitude_auto", False)) and preset == 1:
        min_altitude = max(min_altitude, 10.0)
    if min_altitude > 0.0:
        selected &= mask["solar_altitude_deg"].to_numpy(dtype=float) >= min_altitude
    export = run_metadata.get("export_window", {})
    start_value = export.get("start_day_index", -1)
    end_value = export.get("end_day_index", -1)
    start = -1 if start_value is None else int(start_value)
    end = -1 if end_value is None else int(end_value)
    day_index = mask["day_of_year"].to_numpy(dtype=np.int64) - 1
    if start >= 0:
        selected &= day_index >= start
    if end >= 0:
        selected &= day_index <= end
    export_altitude = float(export.get("min_altitude_degrees", 0.0) or 0.0)
    if export_altitude > 0.0:
        selected &= mask["solar_altitude_deg"].to_numpy(dtype=float) >= export_altitude
    return selected


def _coverage_arrays(mask: pd.DataFrame, coverage: pd.DataFrame):
    aggregated = coverage.groupby(["day_of_year", "minute_of_day"], as_index=False).agg(
        covered_minutes=("covered_minutes", "sum"),
        catalog_time_index=("catalog_time_index", "min"),
    )
    mask_keys = _minute_keys(
        mask["day_of_year"].to_numpy(), mask["minute_of_day"].to_numpy()
    )
    keys = _minute_keys(
        aggregated["day_of_year"].to_numpy(), aggregated["minute_of_day"].to_numpy()
    )
    indices = np.searchsorted(mask_keys, keys)
    if ((indices >= len(mask_keys)).any()
            or not np.array_equal(mask_keys[indices], keys)):
        raise ValueError("coverage rows fall outside the calendar mask")
    present = np.zeros(len(mask), dtype=bool)
    covered = np.zeros(len(mask), dtype=np.float64)
    time_index = np.full(len(mask), -1, dtype=np.int32)
    present[indices] = True
    covered[indices] = aggregated["covered_minutes"].to_numpy(dtype=float)
    time_index[indices] = aggregated["catalog_time_index"].to_numpy(dtype=np.int32)
    return present, covered, time_index


def _combine_coverage_status(values: pd.Series) -> int:
    statuses = set(int(value) for value in values)
    if MISSING in statuses:
        return MISSING
    if UNSUPPORTED in statuses:
        return UNSUPPORTED
    if COMPLETE in statuses:
        return COMPLETE
    return NOT_APPLICABLE


def _dense_v2_frame_single_group(
    sparse: pd.DataFrame,
    groups: pd.DataFrame,
    mask: pd.DataFrame,
    scenario_id: str,
    run_id: str,
    coverage: pd.DataFrame | None = None,
    run_metadata: dict | None = None,
) -> pd.DataFrame:
    validate_v2_inputs(sparse, mask, coverage, run_metadata)
    if run_metadata is not None:
        expected_run = str(run_metadata.get("run_id", ""))
        if run_id and run_id != expected_run:
            raise ValueError("run_id and run metadata disagree")
        run_id = expected_run
        scenario_id = scenario_id or str(run_metadata.get("scenario_id", ""))
    metadata = _scenario_metadata(sparse) if not sparse.empty else {
        "prototype": (run_metadata or {}).get("prototype"),
        "material": (run_metadata or {}).get("material"),
        "latitude": (run_metadata or {}).get("latitude", np.nan),
        "rho_normal": (run_metadata or {}).get("rho_normal", np.nan),
    }
    latitude = _float_or_nan(metadata.get("latitude"))
    rho_normal = _float_or_nan(metadata.get("rho_normal"))
    day = mask["day_of_year"].to_numpy(dtype=np.int64)
    minute = mask["minute_of_day"].to_numpy(dtype=np.int64)
    daylight = mask["is_daylight"].to_numpy(dtype=np.int64) != 0
    total = len(mask)
    output: Dict[str, object] = {
        "scenario_id": np.repeat(scenario_id, total),
        "run_id": np.repeat(run_id, total),
        "prototype": np.repeat(_text(metadata.get("prototype")), total),
        "material": np.repeat(_text(metadata.get("material")), total),
        "latitude": np.full(total, latitude, dtype=np.float64),
        "rho_normal": np.full(total, rho_normal, dtype=np.float64),
        "date": mask["date"].to_numpy(),
        "year": mask["year"].to_numpy(dtype=np.int32),
        "month": mask["month"].to_numpy(dtype=np.int8),
        "day": mask["day"].to_numpy(dtype=np.int8),
        "hour": mask["hour"].to_numpy(dtype=np.int8),
        "minute": mask["minute"].to_numpy(dtype=np.int8),
        "minute_of_day": minute.astype(np.int16),
        "day_of_year": day.astype(np.int16),
        "time_basis": mask["time_basis"].to_numpy(dtype=np.int8),
        "catalog_time_index": np.full(total, -1, dtype=np.int32),
        "solar_altitude_deg": mask["solar_altitude_deg"].to_numpy(dtype=np.float64),
        "solar_azimuth_deg": mask["solar_azimuth_deg"].to_numpy(dtype=np.float64),
        "is_daylight": daylight,
        "is_h_ge_10": mask["is_h_ge_10"].to_numpy(dtype=np.int64) != 0,
        "is_cn24_term_day": mask["is_cn24_term_day"].to_numpy(dtype=np.int64) != 0,
    }
    for name in _OVERLAY_COLUMNS:
        if name in ("catalog_time_index", "available_detectors", "active_detectors", "event_count"):
            output[name] = np.zeros(total, dtype=np.int64)
        elif name.endswith("_detectors") or name in ("coverage_status", "rough_coverage", "exemption_model"):
            output[name] = np.zeros(total, dtype=np.int64)
        else:
            output[name] = np.full(total, np.nan, dtype=np.float64)
    output["coverage_status"] = np.full(total, MISSING, dtype=np.int64)
    output["rough_coverage"] = np.zeros(total, dtype=np.int64)
    output["exemption_model"] = np.zeros(total, dtype=np.int64)
    output["available_detectors"] = np.zeros(total, dtype=np.int64)
    output["active_detectors"] = np.zeros(total, dtype=np.int64)
    output["event_count"] = np.zeros(total, dtype=np.int64)
    output["catalog_time_index"] = np.full(total, -1, dtype=np.int32)
    output["min_theta_view_deg"] = np.full(total, np.nan, dtype=np.float64)

    computed = np.zeros(total, dtype=bool)
    if coverage is not None and run_metadata is not None:
        selected = _selection_mask(mask, run_metadata)
        output["coverage_status"][(~daylight) | (~selected)] = NOT_APPLICABLE
        present, covered, catalog_time_index = _coverage_arrays(mask, coverage)
        computed = present & daylight & selected
        output["coverage_status"][computed] = COMPLETE
        for name in _OVERLAY_COLUMNS:
            if name in ("covered_minutes", "min_theta_view_deg"):
                continue
            if np.issubdtype(output[name].dtype, np.floating):
                output[name][computed] = 0.0
        output["covered_minutes"][computed] = covered[computed]
        output["catalog_time_index"][computed] = catalog_time_index[computed]

    for group_row in groups.itertuples(index=False):
        group_id = int(group_row.group_id)
        group = sparse[sparse["group_id"] == group_id]
        output["group_id"] = np.full(total, group_id, dtype=np.int32)
        output["group_code"] = np.repeat(_text(group_row.group_code), total)
        output["group_name"] = np.repeat(_text(group_row.group_name), total)
        output["receptor_domain"] = np.full(total, int(group_row.receptor_domain), dtype=np.int8)
        output["receptor_type"] = np.full(total, int(group_row.receptor_type), dtype=np.int8)
        output["group_detector_count"] = np.full(
            total, int(group_row.group_detector_count), dtype=np.int32
        )
        output["available_detectors"][computed] = int(group_row.group_detector_count)
        if group.empty:
            continue
        mask_keys = _minute_keys(day, minute)
        keys = _minute_keys(
            group["day_of_year"].to_numpy(), group["minute_of_day"].to_numpy()
        )
        if len(np.unique(keys)) != len(keys):
            raise ValueError(f"group {group_id} has duplicate (day, minute) rows")
        indices = _lookup_indices(mask_keys, keys)
        for name in _OVERLAY_COLUMNS:
            output[name][indices] = group[name].to_numpy()
    # Missing remains MISSING even at night; an active sparse bin is evidence and
    # is never erased by a one-minute mask-boundary discrepancy.
    active_night = (~daylight) & (output["active_detectors"] > 0)
    if active_night.any():
        output["is_daylight"][active_night] = True
    return pd.DataFrame(output)


def _dense_v2_frame(
    sparse: pd.DataFrame,
    groups: pd.DataFrame,
    mask: pd.DataFrame,
    scenario_id: str,
    run_id: str,
    coverage: pd.DataFrame | None = None,
    run_metadata: dict | None = None,
) -> pd.DataFrame:
    frames = []
    for group_id in groups["group_id"].drop_duplicates().sort_values():
        one = groups[groups["group_id"] == group_id]
        frames.append(_dense_v2_frame_single_group(
            sparse, one, mask, scenario_id, run_id, coverage, run_metadata,
        ))
    if not frames:
        raise ValueError("v2 group table is empty")
    return pd.concat(frames, ignore_index=True)


def materialize_month_hour_v2(
    sparse: pd.DataFrame,
    groups: pd.DataFrame,
    mask: pd.DataFrame,
    scenario_id: str,
    run_id: str,
    coverage: pd.DataFrame | None = None,
    run_metadata: dict | None = None,
) -> pd.DataFrame:
    dense = _dense_v2_frame(
        sparse, groups, mask, scenario_id, run_id, coverage, run_metadata
    )
    metric_means = [
        "mean_lv_cie20_cdm2", "mean_lv_cie40_cdm2", "mean_lv_cie60_cdm2",
        "mean_lv_holladay_cdm2", "mean_irefl_wm2",
    ]
    metric_peaks = [
        "max_b_cdm2", "max_lv_cie20_cdm2", "max_lv_cie40_cdm2",
        "max_lv_cie60_cdm2", "max_lv_holladay_cdm2", "max_irefl_wm2",
        "peak_projected_irefl_wm2", "max_lspec_cdm2",
    ]
    rows = []
    for (group_id, date, hour), part in dense.groupby(
        ["group_id", "date", "hour"], sort=True
    ):
        covered = part["covered_minutes"].fillna(0.0)
        total = float(covered.sum())
        first = part.iloc[0]
        row = {
            "scenario_id": scenario_id,
            "run_id": run_id,
            "group_id": int(group_id),
            "group_code": first["group_code"],
            "group_name": first["group_name"],
            "receptor_domain": first["receptor_domain"],
            "receptor_type": first["receptor_type"],
            "group_detector_count": int(part["group_detector_count"].max()),
            "date": date,
            "year": int(first["year"]),
            "month": int(first["month"]),
            "day": int(first["day"]),
            "day_of_year": int(first["day_of_year"]),
            "hour": int(hour),
            "minute_of_day": int(hour) * 60,
            "time_basis": int(first["time_basis"]),
            "available_detectors": int(part["available_detectors"].max()),
            "active_detectors": int(part["active_detectors"].max()),
            "event_count": int(part["event_count"].sum()),
            "covered_minutes": total,
            "raw_s4_exceeded_minutes": float(part["raw_s4_exceeded_minutes"].max()),
            "net_s4_exceeded_minutes": float(part["net_s4_exceeded_minutes"].max()),
            "exempt_s4_minutes": float(part["exempt_s4_minutes"].max()),
            "coverage_status": _combine_coverage_status(part["coverage_status"]),
            "rough_coverage": int(part["rough_coverage"].max()),
            "exemption_model": int(part["exemption_model"].max()),
            "solar_altitude_deg": float(part["solar_altitude_deg"].mean()),
            "solar_azimuth_deg": float(part["solar_azimuth_deg"].mean()),
            "min_theta_view_deg": float(part["min_theta_view_deg"].min()),
            "s1_active_detectors": int(part["s1_active_detectors"].max()),
            "s2_time_qualified_detectors": int(part["s2_time_qualified_detectors"].max()),
            "s2_luminance_exceeded_detectors": int(
                part["s2_luminance_exceeded_detectors"].max()
            ),
            "s3_qualified_detectors": int(part["s3_qualified_detectors"].max()),
            "s4_raw_exceeded_detectors": int(part["s4_raw_exceeded_detectors"].max()),
            "s4_net_failed_detectors": int(part["s4_net_failed_detectors"].max()),
        }
        for name in metric_peaks:
            row[name.replace("max_", "peak_")] = float(part[name].max())
        for name in metric_means:
            weights = covered.to_numpy()
            values = part[name].to_numpy(dtype=float)
            valid = np.isfinite(values) & (weights > 0.0)
            row[name] = (
                float(np.dot(values[valid], weights[valid]) / weights[valid].sum())
                if valid.any() and weights[valid].sum() > 0.0
                else np.nan
            )
        rows.append(row)
    return pd.DataFrame(rows)


def materialize_dense_v2(
    sparse: pd.DataFrame,
    groups: pd.DataFrame,
    mask: pd.DataFrame,
    output_path: str,
    fmt: str,
    scenario_id: str,
    run_id: str,
    coverage: pd.DataFrame | None = None,
    run_metadata: dict | None = None,
) -> int:
    frame = _dense_v2_frame(
        sparse, groups, mask, scenario_id, run_id, coverage, run_metadata
    )
    path = Path(output_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    if fmt == "parquet":
        frame.to_parquet(path, index=False)
    elif fmt == "csv":
        frame.to_csv(path, index=False)
    else:
        raise ValueError(f"unsupported dense format '{fmt}'")
    return len(frame)

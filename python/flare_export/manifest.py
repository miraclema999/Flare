"""Manifest and hashing helpers."""

from __future__ import annotations

import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, Optional

from .schema import SCHEMA_VERSION


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def group_map_hash(groups_path: Optional[str], groups_table) -> str:
    digest = hashlib.sha256()
    if groups_path and Path(groups_path).exists():
        digest.update(Path(groups_path).read_bytes())
    else:
        digest.update(groups_table.to_csv(index=False).encode("utf-8"))
    return digest.hexdigest()


def write_manifest(
    path: str,
    *,
    mode: str,
    fmt: str,
    output_path: str,
    row_count: int,
    scenario_id: str,
    run_id: str,
    time_basis: int,
    prototype: Optional[str],
    material: Optional[str],
    latitude: Optional[float],
    sparse_path: Optional[str],
    mask_path: Optional[str],
    groups_path: Optional[str],
    groups_table,
    schema_version: str = SCHEMA_VERSION,
    rule_version: Optional[str] = None,
    coverage_path: Optional[str] = None,
    run_metadata_path: Optional[str] = None,
) -> Dict[str, Any]:
    payload: Dict[str, Any] = {
        "schema_version": schema_version,
        "rule_version": rule_version,
        "generated_utc": datetime.now(timezone.utc).isoformat(),
        "mode": mode,
        "format": fmt,
        "output": str(Path(output_path).resolve()),
        "row_count": int(row_count),
        "sha256": sha256_file(output_path),
        "scenario_id": scenario_id,
        "run_id": run_id,
        "time_basis": int(time_basis),
        "prototype": prototype,
        "material": material,
        "latitude": latitude,
        "group_count": int(len(groups_table)),
        "group_map_hash": group_map_hash(groups_path, groups_table),
        "sparse": None,
        "calendar_mask": None,
        "coverage": None,
        "run_metadata": None,
    }
    if sparse_path:
        payload["sparse"] = {
            "path": str(Path(sparse_path).resolve()),
            "sha256": sha256_file(sparse_path),
        }
    if mask_path:
        payload["calendar_mask"] = {
            "path": str(Path(mask_path).resolve()),
            "sha256": sha256_file(mask_path),
        }
    if coverage_path:
        payload["coverage"] = {
            "path": str(Path(coverage_path).resolve()),
            "sha256": sha256_file(coverage_path),
        }
    if run_metadata_path:
        payload["run_metadata"] = {
            "path": str(Path(run_metadata_path).resolve()),
            "sha256": sha256_file(run_metadata_path),
        }
    with open(path, "w", encoding="utf-8") as stream:
        json.dump(payload, stream, indent=2, sort_keys=False)
        stream.write("\n")
    return payload

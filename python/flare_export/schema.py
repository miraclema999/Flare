"""Shared column names, dtypes and CSV/Parquet helpers."""

from __future__ import annotations

import os
from pathlib import Path
from typing import Dict

import pandas as pd

SCHEMA_VERSION = "flare.group_minutes.v1"

# Columns written by FlareReaders.ExportGroupMinutes, in file order.
SPARSE_COLUMNS = [
    "scenario_id",
    "run_id",
    "prototype",
    "material",
    "latitude",
    "rho_normal",
    "group_id",
    "group_code",
    "group_name",
    "receptor_domain",
    "receptor_type",
    "group_detector_count",
    "catalog_time_index",
    "date",
    "year",
    "month",
    "day",
    "hour",
    "minute",
    "minute_of_day",
    "day_of_year",
    "time_basis",
    "available_detectors",
    "active_detectors",
    "event_count",
    "two_bounce_event_count",
    "neg_elev_event_count",
    "max_n_panels",
    "solar_altitude_deg",
    "max_b_cdm2",
    "mean_lv_cie20_cdm2",
    "max_lv_cie20_cdm2",
    "mean_lv_cie40_cdm2",
    "p50_lv_cie40_cdm2",
    "p95_lv_cie40_cdm2",
    "max_lv_cie40_cdm2",
    "mean_lv_cie60_cdm2",
    "max_lv_cie60_cdm2",
    "mean_lv_holladay_cdm2",
    "max_lv_holladay_cdm2",
    "mean_irefl_wm2",
    "max_irefl_wm2",
    "max_lspec_cdm2",
    "min_theta_view_deg",
    "s1_active_detectors",
    "s2_active_detectors",
    "s3_qualified_detectors",
    "s4_lv_exceeded_detectors",
    "s4_failed_detectors",
    "s4_failed_noexempt_detectors",
]

SPARSE_INT_COLUMNS = [
    "group_id",
    "receptor_domain",
    "receptor_type",
    "group_detector_count",
    "catalog_time_index",
    "year",
    "month",
    "day",
    "hour",
    "minute",
    "minute_of_day",
    "day_of_year",
    "time_basis",
    "available_detectors",
    "active_detectors",
    "event_count",
    "two_bounce_event_count",
    "neg_elev_event_count",
    "max_n_panels",
    "s1_active_detectors",
    "s2_active_detectors",
    "s3_qualified_detectors",
    "s4_lv_exceeded_detectors",
    "s4_failed_detectors",
    "s4_failed_noexempt_detectors",
]

SPARSE_FLOAT_COLUMNS = [
    "latitude",
    "rho_normal",
    "solar_altitude_deg",
    "max_b_cdm2",
    "mean_lv_cie20_cdm2",
    "max_lv_cie20_cdm2",
    "mean_lv_cie40_cdm2",
    "p50_lv_cie40_cdm2",
    "p95_lv_cie40_cdm2",
    "max_lv_cie40_cdm2",
    "mean_lv_cie60_cdm2",
    "max_lv_cie60_cdm2",
    "mean_lv_holladay_cdm2",
    "max_lv_holladay_cdm2",
    "mean_irefl_wm2",
    "max_irefl_wm2",
    "max_lspec_cdm2",
    "min_theta_view_deg",
]

SPARSE_STRING_COLUMNS = [
    "scenario_id",
    "run_id",
    "prototype",
    "material",
    "group_code",
    "group_name",
    "date",
]

SPARSE_DTYPES: Dict[str, str] = {
    **{name: "int64" for name in SPARSE_INT_COLUMNS},
    **{name: "float64" for name in SPARSE_FLOAT_COLUMNS},
    **{name: "string" for name in SPARSE_STRING_COLUMNS},
}

SCHEMA_VERSION_V2 = "flare.group_minutes.v2"
SPARSE_COLUMNS_V2 = [
    "scenario_id", "run_id", "prototype", "material", "latitude", "rho_normal",
    "group_id", "group_code", "group_name", "receptor_domain", "receptor_type",
    "group_detector_count", "catalog_time_index", "date", "year", "month", "day",
    "hour", "minute", "minute_of_day", "day_of_year", "time_basis",
    "available_detectors", "active_detectors", "event_count", "solar_altitude_deg",
    "max_b_cdm2", "mean_lv_cie20_cdm2", "max_lv_cie20_cdm2",
    "mean_lv_cie40_cdm2", "max_lv_cie40_cdm2", "mean_lv_cie60_cdm2",
    "max_lv_cie60_cdm2", "mean_lv_holladay_cdm2", "max_lv_holladay_cdm2",
    "mean_irefl_wm2", "max_irefl_wm2", "peak_projected_irefl_wm2",
    "max_lspec_cdm2", "min_theta_view_deg", "covered_minutes",
    "raw_s4_exceeded_minutes", "net_s4_exceeded_minutes", "exempt_s4_minutes",
    "s1_active_detectors", "s2_time_qualified_detectors",
    "s2_luminance_exceeded_detectors", "s3_qualified_detectors",
    "s4_raw_exceeded_detectors", "s4_net_failed_detectors",
    "coverage_status", "rough_coverage", "exemption_model",
]

SPARSE_INT_COLUMNS_V2 = [
    "group_id", "receptor_domain", "receptor_type", "group_detector_count",
    "catalog_time_index", "year", "month", "day", "hour", "minute",
    "minute_of_day", "day_of_year", "time_basis", "available_detectors",
    "active_detectors", "event_count", "s1_active_detectors",
    "s2_time_qualified_detectors", "s2_luminance_exceeded_detectors",
    "s3_qualified_detectors", "s4_raw_exceeded_detectors",
    "s4_net_failed_detectors", "coverage_status", "rough_coverage", "exemption_model",
]

SPARSE_FLOAT_COLUMNS_V2 = [
    "latitude", "rho_normal", "solar_altitude_deg", "max_b_cdm2",
    "mean_lv_cie20_cdm2", "max_lv_cie20_cdm2", "mean_lv_cie40_cdm2",
    "max_lv_cie40_cdm2", "mean_lv_cie60_cdm2", "max_lv_cie60_cdm2",
    "mean_lv_holladay_cdm2", "max_lv_holladay_cdm2", "mean_irefl_wm2",
    "max_irefl_wm2", "peak_projected_irefl_wm2", "max_lspec_cdm2",
    "min_theta_view_deg", "covered_minutes", "raw_s4_exceeded_minutes",
    "net_s4_exceeded_minutes", "exempt_s4_minutes",
]

SPARSE_DTYPES_V2: Dict[str, str] = {
    **{name: "int64" for name in SPARSE_INT_COLUMNS_V2},
    **{name: "float64" for name in SPARSE_FLOAT_COLUMNS_V2},
    **{name: "string" for name in SPARSE_STRING_COLUMNS},
}

GROUP_COLUMNS = [
    "group_id",
    "group_code",
    "group_name",
    "receptor_domain",
    "receptor_type",
    "group_detector_count",
]

MASK_COLUMNS = [
    "latitude",
    "date",
    "year",
    "month",
    "day",
    "day_of_year",
    "hour",
    "minute",
    "minute_of_day",
    "time_basis",
    "solar_altitude_deg",
    "solar_azimuth_deg",
    "is_daylight",
    "is_h_ge_10",
    "is_cn24_term_day",
]

MASK_DTYPES: Dict[str, str] = {
    "latitude": "float64",
    "date": "string",
    "year": "int64",
    "month": "int64",
    "day": "int64",
    "day_of_year": "int64",
    "hour": "int64",
    "minute": "int64",
    "minute_of_day": "int64",
    "time_basis": "int64",
    "solar_altitude_deg": "float64",
    "solar_azimuth_deg": "float64",
    "is_daylight": "int64",
    "is_h_ge_10": "int64",
    "is_cn24_term_day": "int64",
}


COVERAGE_COLUMNS = [
    "catalog_time_index", "date", "year", "month", "day", "day_of_year",
    "hour", "minute", "minute_of_day", "time_basis", "covered_minutes", "hoy",
]

COVERAGE_DTYPES: Dict[str, str] = {
    "catalog_time_index": "int64",
    "date": "string",
    "year": "int64",
    "month": "int64",
    "day": "int64",
    "day_of_year": "int64",
    "hour": "int64",
    "minute": "int64",
    "minute_of_day": "int64",
    "time_basis": "int64",
    "covered_minutes": "float64",
    "hoy": "float64",
}


def _read_csv(path: str, dtypes: Dict[str, str]) -> pd.DataFrame:
    return pd.read_csv(path, dtype=dtypes, keep_default_na=True)


def is_text_table(path: str) -> bool:
    name = Path(path).name.lower()
    return name.endswith((".csv", ".txt", ".csv.gz", ".txt.gz"))


def read_table(path: str, kind: str = "sparse") -> pd.DataFrame:
    """Read a sparse group-minute or calendar-mask CSV/CSV.GZ/Parquet table."""
    name = Path(path).name.lower()
    if kind == "sparse_v2":
        dtypes = SPARSE_DTYPES_V2
        required = SPARSE_COLUMNS_V2
    elif kind == "coverage":
        dtypes = COVERAGE_DTYPES
        required = COVERAGE_COLUMNS
    else:
        dtypes = SPARSE_DTYPES if kind == "sparse" else MASK_DTYPES
        required = SPARSE_COLUMNS if kind == "sparse" else MASK_COLUMNS
    if name.endswith(".parquet"):
        frame = pd.read_parquet(path)
    elif is_text_table(path):
        frame = _read_csv(path, dtypes)
    else:
        raise ValueError(f"unsupported table extension '{Path(path).suffix}'")
    missing = [name for name in required if name not in frame.columns]
    if missing:
        raise ValueError(
            f"{os.path.basename(path)} is missing columns: {', '.join(missing)}"
        )
    return frame


_DOMAIN_BY_NAME = {
    "FACADE_WINDOW": 0,
    "WINDOW": 0,
    "STATIONARY_PLAZA": 1,
    "PLAZA": 1,
    "DRIVER_ROAD": 2,
    "ROAD": 2,
    "DRIVER": 2,
}

_TYPE_BY_NAME = {
    "WINDOW": 0,
    "PLAZA": 1,
    "ROAD_FLAT": 2,
    "FLAT": 2,
    "ROAD_SLOPE": 3,
    "SLOPE": 3,
}


def _enum_value(value, names, label: str) -> int:
    if isinstance(value, str):
        text = value.strip()
        try:
            return int(text)
        except ValueError:
            upper = text.upper()
            if upper in names:
                return names[upper]
            raise ValueError(f"unknown {label} '{value}'") from None
    return int(value)


def read_groups(path: str) -> pd.DataFrame:
    frame = pd.read_csv(
        path,
        dtype={
            "group_id": "int64",
            "group_code": "string",
            "group_name": "string",
            "group_detector_count": "int64",
        },
        keep_default_na=True,
    )
    missing = [name for name in GROUP_COLUMNS if name not in frame.columns]
    if missing:
        raise ValueError(
            f"{os.path.basename(path)} is missing columns: {', '.join(missing)}"
        )
    if frame["group_id"].duplicated().any():
        raise ValueError("group sidecar has duplicate group_id values")
    frame["receptor_domain"] = [
        _enum_value(value, _DOMAIN_BY_NAME, "receptor_domain")
        for value in frame["receptor_domain"]
    ]
    frame["receptor_type"] = [
        _enum_value(value, _TYPE_BY_NAME, "receptor_type")
        for value in frame["receptor_type"]
    ]
    return frame.sort_values("group_id").reset_index(drop=True)


def write_table(frame: pd.DataFrame, path: str, fmt: str) -> None:
    if fmt == "parquet":
        frame.to_parquet(path, index=False, compression="zstd")
    elif fmt == "csv":
        frame.to_csv(path, index=False, na_rep="", encoding="utf-8-sig")
    else:
        raise ValueError(f"unknown format '{fmt}'")

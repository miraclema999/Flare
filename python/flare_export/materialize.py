"""Sparse -> dense / month-hour materialisation."""

from __future__ import annotations

import os
from pathlib import Path
from typing import Dict, Iterable, Optional

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.csv as pacsv
import pyarrow.parquet as pq

from .groups import DOMAIN_NAMES, RECEPTOR_TYPE_NAMES

DENSE_METRIC_COLUMNS = [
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
]

DENSE_INT_METRIC_COLUMNS = [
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

DENSE_SCHEMA = pa.schema(
    [
        ("scenario_id", pa.string()),
        ("run_id", pa.string()),
        ("prototype", pa.string()),
        ("material", pa.string()),
        ("latitude", pa.float64()),
        ("rho_normal", pa.float64()),
        ("group_id", pa.int32()),
        ("group_code", pa.string()),
        ("group_name", pa.string()),
        ("receptor_domain", pa.int8()),
        ("receptor_type", pa.int8()),
        ("group_detector_count", pa.int32()),
        ("date", pa.string()),
        ("year", pa.int32()),
        ("month", pa.int8()),
        ("day", pa.int8()),
        ("day_of_year", pa.int16()),
        ("hour", pa.int8()),
        ("minute", pa.int8()),
        ("minute_of_day", pa.int16()),
        ("time_basis", pa.int8()),
        ("catalog_time_index", pa.int32()),
        ("solar_altitude_deg", pa.float64()),
        ("solar_azimuth_deg", pa.float64()),
        ("is_daylight", pa.bool_()),
        ("is_h_ge_10", pa.bool_()),
        ("is_cn24_term_day", pa.bool_()),
        ("available_detectors", pa.int32()),
        ("active_detectors", pa.int32()),
        ("event_count", pa.int64()),
        ("two_bounce_event_count", pa.int32()),
        ("neg_elev_event_count", pa.int32()),
        ("max_n_panels", pa.int32()),
        ("max_b_cdm2", pa.float64()),
        ("mean_lv_cie20_cdm2", pa.float64()),
        ("max_lv_cie20_cdm2", pa.float64()),
        ("mean_lv_cie40_cdm2", pa.float64()),
        ("p50_lv_cie40_cdm2", pa.float64()),
        ("p95_lv_cie40_cdm2", pa.float64()),
        ("max_lv_cie40_cdm2", pa.float64()),
        ("mean_lv_cie60_cdm2", pa.float64()),
        ("max_lv_cie60_cdm2", pa.float64()),
        ("mean_lv_holladay_cdm2", pa.float64()),
        ("max_lv_holladay_cdm2", pa.float64()),
        ("mean_irefl_wm2", pa.float64()),
        ("max_irefl_wm2", pa.float64()),
        ("max_lspec_cdm2", pa.float64()),
        ("min_theta_view_deg", pa.float64()),
        ("s1_active_detectors", pa.int32()),
        ("s2_active_detectors", pa.int32()),
        ("s3_qualified_detectors", pa.int32()),
        ("s4_lv_exceeded_detectors", pa.int32()),
        ("s4_failed_detectors", pa.int32()),
        ("s4_failed_noexempt_detectors", pa.int32()),
    ]
)


def prepare_mask(mask: pd.DataFrame) -> pd.DataFrame:
    frame = mask.sort_values(["day_of_year", "minute_of_day"]).reset_index(drop=True)
    if frame.empty:
        raise ValueError("calendar mask is empty")
    keys = (frame["day_of_year"].to_numpy(dtype=np.int64) - 1) * 1440 + frame[
        "minute_of_day"
    ].to_numpy(dtype=np.int64)
    if len(keys) == 0 or np.any(np.diff(keys) != 1):
        raise ValueError(
            "calendar mask must contain every selected minute exactly once"
        )
    return frame


def _minute_keys(day_of_year: np.ndarray, minute_of_day: np.ndarray) -> np.ndarray:
    return (day_of_year.astype(np.int64) - 1) * 1440 + minute_of_day.astype(
        np.int64
    )


def _lookup_indices(mask_keys: np.ndarray, keys: np.ndarray) -> np.ndarray:
    indices = np.searchsorted(mask_keys, keys)
    if (
        (indices < 0).any()
        or (indices >= len(mask_keys)).any()
        or not np.array_equal(mask_keys[indices], keys)
    ):
        raise ValueError("sparse rows fall outside the calendar mask")
    return indices


def _text(value) -> str:
    if value is None:
        return ""
    try:
        if pd.isna(value):
            return ""
    except (TypeError, ValueError):
        pass
    return str(value)


def _scenario_metadata(sparse: pd.DataFrame) -> Dict[str, object]:
    if sparse.empty:
        return {
            "prototype": "",
            "material": "",
            "latitude": np.nan,
            "rho_normal": np.nan,
        }
    first = sparse.iloc[0]
    latitude = first.get("latitude", np.nan)
    rho_normal = first.get("rho_normal", np.nan)
    return {
        "prototype": _text(first.get("prototype")),
        "material": _text(first.get("material")),
        "latitude": np.nan if pd.isna(latitude) else float(latitude),
        "rho_normal": np.nan if pd.isna(rho_normal) else float(rho_normal),
    }


def _overlay(
    arrays: Dict[str, np.ndarray],
    group: pd.DataFrame,
    key_index: np.ndarray,
    columns: Iterable[str],
) -> None:
    for name in columns:
        target = arrays[name]
        target[key_index] = group[name].to_numpy()


def _group_table(
    group_row,
    sparse: pd.DataFrame,
    mask: pd.DataFrame,
    scenario_id: str,
    run_id: str,
    metadata: Dict[str, object],
    csv_mode: bool,
) -> pa.Table:
    count = int(group_row.group_detector_count)
    total = len(mask)
    day = mask["day_of_year"].to_numpy(dtype=np.int64)
    minute_of_day = mask["minute_of_day"].to_numpy(dtype=np.int64)
    daylight = mask["is_daylight"].to_numpy(dtype=np.int64) != 0
    arrays: Dict[str, np.ndarray] = {
        "scenario_id": np.repeat(scenario_id, total),
        "run_id": np.repeat(run_id, total),
        "prototype": np.repeat(_text(metadata.get("prototype")), total),
        "material": np.repeat(_text(metadata.get("material")), total),
        "latitude": np.full(total, metadata.get("latitude", np.nan), dtype=np.float64),
        "rho_normal": np.full(
            total, metadata.get("rho_normal", np.nan), dtype=np.float64
        ),
        "group_id": np.full(total, int(group_row.group_id), dtype=np.int32),
        "group_code": np.repeat(_text(group_row.group_code), total),
        "group_name": np.repeat(_text(group_row.group_name), total),
        "receptor_domain": np.full(total, int(group_row.receptor_domain), dtype=np.int8),
        "receptor_type": np.full(total, int(group_row.receptor_type), dtype=np.int8),
        "group_detector_count": np.full(total, count, dtype=np.int32),
        "date": np.array([_text(value) for value in mask["date"]], dtype=object),
        "year": mask["year"].to_numpy(dtype=np.int32),
        "month": mask["month"].to_numpy(dtype=np.int8),
        "day": mask["day"].to_numpy(dtype=np.int8),
        "day_of_year": day.astype(np.int16),
        "hour": mask["hour"].to_numpy(dtype=np.int8),
        "minute": mask["minute"].to_numpy(dtype=np.int8),
        "minute_of_day": minute_of_day.astype(np.int16),
        "time_basis": mask["time_basis"].to_numpy(dtype=np.int8),
        "catalog_time_index": np.full(total, -1, dtype=np.int32),
        "solar_altitude_deg": mask["solar_altitude_deg"].to_numpy(dtype=np.float64),
        "solar_azimuth_deg": mask["solar_azimuth_deg"].to_numpy(dtype=np.float64),
        "is_daylight": daylight,
        "is_h_ge_10": mask["is_h_ge_10"].to_numpy(dtype=np.int64) != 0,
        "is_cn24_term_day": mask["is_cn24_term_day"].to_numpy(dtype=np.int64) != 0,
        "available_detectors": np.where(daylight, count, 0).astype(np.int32),
        "active_detectors": np.zeros(total, dtype=np.int32),
        "event_count": np.zeros(total, dtype=np.int64),
        "two_bounce_event_count": np.zeros(total, dtype=np.int32),
        "neg_elev_event_count": np.zeros(total, dtype=np.int32),
        "max_n_panels": np.zeros(total, dtype=np.int32),
        "max_b_cdm2": np.zeros(total, dtype=np.float64),
        "mean_lv_cie20_cdm2": np.zeros(total, dtype=np.float64),
        "max_lv_cie20_cdm2": np.zeros(total, dtype=np.float64),
        "mean_lv_cie40_cdm2": np.zeros(total, dtype=np.float64),
        "p50_lv_cie40_cdm2": np.zeros(total, dtype=np.float64),
        "p95_lv_cie40_cdm2": np.zeros(total, dtype=np.float64),
        "max_lv_cie40_cdm2": np.zeros(total, dtype=np.float64),
        "mean_lv_cie60_cdm2": np.zeros(total, dtype=np.float64),
        "max_lv_cie60_cdm2": np.zeros(total, dtype=np.float64),
        "mean_lv_holladay_cdm2": np.zeros(total, dtype=np.float64),
        "max_lv_holladay_cdm2": np.zeros(total, dtype=np.float64),
        "mean_irefl_wm2": np.zeros(total, dtype=np.float64),
        "max_irefl_wm2": np.zeros(total, dtype=np.float64),
        "max_lspec_cdm2": np.zeros(total, dtype=np.float64),
        "min_theta_view_deg": np.full(total, np.nan, dtype=np.float64),
        "s1_active_detectors": np.zeros(total, dtype=np.int32),
        "s2_active_detectors": np.zeros(total, dtype=np.int32),
        "s3_qualified_detectors": np.zeros(total, dtype=np.int32),
        "s4_lv_exceeded_detectors": np.zeros(total, dtype=np.int32),
        "s4_failed_detectors": np.zeros(total, dtype=np.int32),
        "s4_failed_noexempt_detectors": np.zeros(total, dtype=np.int32),
    }
    mask_keys = _minute_keys(day, minute_of_day)
    group = sparse[sparse["group_id"] == int(group_row.group_id)]
    if not group.empty:
        keys = _minute_keys(
            group["day_of_year"].to_numpy(), group["minute_of_day"].to_numpy()
        )
        if len(np.unique(keys)) != len(keys):
            raise ValueError(
                f"group {int(group_row.group_id)} has duplicate (day, minute) rows"
            )
        indices = _lookup_indices(mask_keys, keys)
        _overlay(
            arrays,
            group,
            indices,
            [
                "catalog_time_index",
                "available_detectors",
                "active_detectors",
                "event_count",
                "two_bounce_event_count",
                "neg_elev_event_count",
                "max_n_panels",
                *DENSE_METRIC_COLUMNS,
                "min_theta_view_deg",
                "s1_active_detectors",
                "s2_active_detectors",
                "s3_qualified_detectors",
                "s4_lv_exceeded_detectors",
                "s4_failed_detectors",
                "s4_failed_noexempt_detectors",
            ],
        )
    # A sparse AT bin can straddle sunrise/sunset by less than one mask minute.
    # Never erase an active sparse cell: active evidence overrides the mask
    # night flag for that boundary cell.
    night = ~daylight
    if night.any():
        active_night = night & (arrays["active_detectors"] > 0)
        reset = night & ~active_night
        for name in [
            "available_detectors",
            "active_detectors",
            "max_n_panels",
            *DENSE_INT_METRIC_COLUMNS,
            *DENSE_METRIC_COLUMNS,
        ]:
            arrays[name][reset] = 0
        arrays["min_theta_view_deg"][reset] = np.nan
        arrays["catalog_time_index"][reset] = -1
        arrays["is_daylight"][active_night] = True
    data = {}
    for field in DENSE_SCHEMA:
        values = arrays[field.name]
        if csv_mode and pa.types.is_floating(field.type):
            mask_nan = np.isnan(values)
            data[field.name] = pa.array(values, mask=mask_nan, type=field.type)
        else:
            data[field.name] = pa.array(values, type=field.type)
    return pa.table(data, schema=DENSE_SCHEMA)


def _csv_data_rows(path: str) -> int:
    with open(path, "rb") as stream:
        lines = sum(1 for _ in stream)
    return max(0, lines - 1)


def materialize_dense(
    sparse: pd.DataFrame,
    groups: pd.DataFrame,
    mask: pd.DataFrame,
    output_path: str,
    fmt: str,
    scenario_id: str,
    run_id: str,
    resume: bool = False,
) -> int:
    mask = prepare_mask(mask)
    total = len(mask) * len(groups)
    metadata = _scenario_metadata(sparse)
    if fmt == "csv" and output_path.lower().endswith(".gz"):
        raise ValueError(
            "dense CSV gzip is not supported; write a .csv and compress it, or "
            "write Parquet"
        )
    if resume and fmt != "csv":
        raise ValueError(
            "--resume currently supports --format csv only; resume the CSV and "
            "convert it to Parquet afterwards"
        )
    start_group = 0
    if resume and os.path.exists(output_path):
        completed, remainder = divmod(_csv_data_rows(output_path), len(mask))
        if remainder != 0:
            raise ValueError(
                "the existing dense CSV is not aligned to a group boundary; "
                "delete it or use a fresh output path"
            )
        start_group = min(completed, len(groups))
    if fmt == "parquet":
        writer = pq.ParquetWriter(output_path, DENSE_SCHEMA, compression="zstd")
        try:
            for group_row in groups.itertuples(index=False):
                table = _group_table(
                    group_row, sparse, mask, scenario_id, run_id, metadata,
                    csv_mode=False
                )
                writer.write_table(table)
        finally:
            writer.close()
    elif fmt == "csv":
        mode = "ab" if start_group > 0 else "wb"
        with open(output_path, mode) as sink:
            if start_group == 0:
                # The reference dense CSV is UTF-8 with BOM; pyarrow's
                # writer does not emit one, so write it before the header.
                sink.write(b"\xef\xbb\xbf")
            for index, group_row in enumerate(groups.itertuples(index=False)):
                if index < start_group:
                    continue
                table = _group_table(
                    group_row, sparse, mask, scenario_id, run_id, metadata,
                    csv_mode=True
                )
                pacsv.write_csv(
                    table,
                    sink,
                    write_options=pacsv.WriteOptions(include_header=index == 0),
                )
    else:
        raise ValueError(f"unknown format '{fmt}'")
    return total


def materialize_month_hour(
    sparse: pd.DataFrame,
    groups: pd.DataFrame,
    mask: pd.DataFrame,
    scenario_id: str,
    run_id: str,
) -> pd.DataFrame:
    mask = prepare_mask(mask)
    day = mask["day_of_year"].to_numpy(dtype=np.int64)
    minute_of_day = mask["minute_of_day"].to_numpy(dtype=np.int64)
    mask_keys = _minute_keys(day, minute_of_day)
    daylight = mask["is_daylight"].to_numpy(dtype=np.int64) != 0
    frames = []
    for group_row in groups.itertuples(index=False):
        group_id = int(group_row.group_id)
        count = int(group_row.group_detector_count)
        active = np.zeros(len(mask), dtype=np.int64)
        events = np.zeros(len(mask), dtype=np.int64)
        chunk = sparse[sparse["group_id"] == group_id]
        if not chunk.empty:
            keys = _minute_keys(
                chunk["day_of_year"].to_numpy(), chunk["minute_of_day"].to_numpy()
            )
            indices = _lookup_indices(mask_keys, keys)
            active[indices] = chunk["active_detectors"].to_numpy(dtype=np.int64)
            events[indices] = chunk["event_count"].to_numpy(dtype=np.int64)
        available = np.where(daylight, count, 0).astype(np.int64)
        # Preserve an active AT boundary cell even if the mask minute is just
        # before sunrise / after sunset.
        frame = pd.DataFrame(
            {
                "month": mask["month"].to_numpy(dtype=np.int64),
                "hour": mask["hour"].to_numpy(dtype=np.int64),
                "is_cn24_term_day": mask["is_cn24_term_day"].to_numpy(
                    dtype=np.int64
                ),
                "is_daylight": daylight.astype(np.int64),
                "available": available,
                "active": active,
                "event_count": events,
            }
        )
        active_boundary = frame["active"] > 0
        frame.loc[active_boundary, "is_daylight"] = 1
        frame.loc[active_boundary, "available"] = count
        daylight_frame = frame[frame["is_daylight"] != 0]
        if daylight_frame.empty:
            continue
        aggregated = (
            daylight_frame.groupby(
                ["month", "hour", "is_cn24_term_day"], as_index=False
            )
            .agg(
                daylight_minutes=("is_daylight", "sum"),
                available_detector_minutes=("available", "sum"),
                active_detector_minutes=("active", "sum"),
                active_minutes=("active", lambda values: int((values > 0).sum())),
                event_count=("event_count", "sum"),
            )
            .reset_index(drop=True)
        )
        aggregated.insert(0, "scenario_id", scenario_id)
        aggregated.insert(1, "run_id", run_id)
        aggregated.insert(2, "group_id", group_id)
        aggregated.insert(3, "group_code", _text(group_row.group_code))
        aggregated.insert(4, "group_name", _text(group_row.group_name))
        aggregated.insert(5, "receptor_domain", int(group_row.receptor_domain))
        aggregated.insert(6, "receptor_type", int(group_row.receptor_type))
        aggregated.insert(7, "group_detector_count", count)
        available_sum = aggregated["available_detector_minutes"].to_numpy()
        active_sum = aggregated["active_detector_minutes"].to_numpy()
        aggregated["exposure_rate"] = np.divide(
            active_sum,
            available_sum,
            out=np.zeros(len(aggregated), dtype=np.float64),
            where=available_sum > 0,
        )
        aggregated["active_minute_fraction"] = np.divide(
            aggregated["active_minutes"].to_numpy(dtype=np.float64),
            aggregated["daylight_minutes"].to_numpy(dtype=np.float64),
            out=np.zeros(len(aggregated), dtype=np.float64),
            where=aggregated["daylight_minutes"].to_numpy() > 0,
        )
        aggregated["receptor_domain_name"] = aggregated["receptor_domain"].map(
            DOMAIN_NAMES
        )
        aggregated["receptor_type_name"] = aggregated["receptor_type"].map(
            RECEPTOR_TYPE_NAMES
        )
        aggregated["time_basis"] = int(mask["time_basis"].iloc[0])
        frames.append(aggregated)
    if not frames:
        return pd.DataFrame()
    columns = [
        "scenario_id",
        "run_id",
        "group_id",
        "group_code",
        "group_name",
        "receptor_domain",
        "receptor_domain_name",
        "receptor_type",
        "receptor_type_name",
        "group_detector_count",
        "time_basis",
        "month",
        "hour",
        "is_cn24_term_day",
        "daylight_minutes",
        "active_minutes",
        "active_detector_minutes",
        "available_detector_minutes",
        "event_count",
        "exposure_rate",
        "active_minute_fraction",
    ]
    return pd.concat(frames, ignore_index=True)[columns]


def output_is_parquet(path: str, fmt: Optional[str]) -> str:
    if fmt:
        return fmt
    return "parquet" if Path(path).suffix.lower() == ".parquet" else "csv"

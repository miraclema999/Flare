from __future__ import annotations

import csv
import os
import tempfile
import unittest
from pathlib import Path

import numpy as np
import pandas as pd

from flare_export.groups import load_groups
from flare_export.materialize import (
    materialize_dense,
    materialize_month_hour,
    prepare_mask,
)
from flare_export.schema import GROUP_COLUMNS, SPARSE_COLUMNS, read_table


def make_mask(days: int = 2) -> pd.DataFrame:
    rows = []
    for day_index in range(days):
        month = 6
        day = 21 + day_index
        doy = 172 + day_index
        for minute_of_day in range(1440):
            altitude = 30.0 if 360 <= minute_of_day <= 1080 else -10.0
            rows.append(
                {
                    "latitude": 35.0,
                    "date": f"2001-{month:02d}-{day:02d}",
                    "year": 2001,
                    "month": month,
                    "day": day,
                    "day_of_year": doy,
                    "hour": minute_of_day // 60,
                    "minute": minute_of_day % 60,
                    "minute_of_day": minute_of_day,
                    "time_basis": 2,
                    "solar_altitude_deg": altitude,
                    "solar_azimuth_deg": 180.0,
                    "is_daylight": 1 if altitude > 0 else 0,
                    "is_h_ge_10": 1 if altitude >= 10 else 0,
                    "is_cn24_term_day": 1 if day == 21 else 0,
                }
            )
    return pd.DataFrame(rows)


def make_sparse() -> pd.DataFrame:
    rows = []
    base = {name: 0 for name in SPARSE_COLUMNS}
    base.update(
        {
            "scenario_id": "P1_test_lat35",
            "run_id": "FLR-TEST",
            "prototype": "P1",
            "material": "lowe_16",
            "latitude": 35.0,
            "rho_normal": 0.16,
            "group_code": "P1_1A",
            "group_name": "residential_1A_north",
            "receptor_domain": 0,
            "receptor_type": 0,
            "group_detector_count": 2,
            "date": "2001-06-21",
            "year": 2001,
            "month": 6,
            "day": 21,
            "day_of_year": 172,
            "time_basis": 2,
        }
    )
    rows.append(
        dict(
            base,
            group_id=0,
            catalog_time_index=10,
            hour=10,
            minute=0,
            minute_of_day=600,
            available_detectors=2,
            active_detectors=2,
            event_count=5,
            max_b_cdm2=1000.0,
            min_theta_view_deg=2.5,
            s1_active_detectors=2,
        )
    )
    rows.append(
        dict(
            base,
            group_id=1,
            group_code="P1_EW_W",
            group_name="east_west_road_westbound",
            receptor_domain=2,
            receptor_type=2,
            group_detector_count=3,
            catalog_time_index=11,
            hour=10,
            minute=1,
            minute_of_day=601,
            available_detectors=3,
            active_detectors=1,
            event_count=2,
            max_b_cdm2=500.0,
            min_theta_view_deg=8.0,
            s4_lv_exceeded_detectors=1,
        )
    )
    return pd.DataFrame(rows, columns=SPARSE_COLUMNS)


def make_groups() -> pd.DataFrame:
    return pd.DataFrame(
        [
            {
                "group_id": 0,
                "group_code": "P1_1A",
                "group_name": "residential_1A_north",
                "receptor_domain": 0,
                "receptor_type": 0,
                "group_detector_count": 2,
            },
            {
                "group_id": 1,
                "group_code": "P1_EW_W",
                "group_name": "east_west_road_westbound",
                "receptor_domain": 2,
                "receptor_type": 2,
                "group_detector_count": 3,
            },
        ],
        columns=GROUP_COLUMNS,
    )


class MaterializeTests(unittest.TestCase):
    def test_dense_fills_daylight_and_night_denominators(self):
        mask = make_mask()
        sparse = make_sparse()
        groups = make_groups()
        with tempfile.TemporaryDirectory() as directory:
            output = os.path.join(directory, "dense.parquet")
            rows = materialize_dense(
                sparse, groups, mask, output, "parquet",
                "P1_test_lat35", "FLR-TEST")
            self.assertEqual(rows, len(groups) * len(mask))
            frame = pd.read_parquet(output)
            self.assertEqual(len(frame), rows)
            group0 = frame[frame["group_id"] == 0]
            noon = group0[group0["minute_of_day"] == 600].iloc[0]
            self.assertTrue(bool(noon["is_daylight"]))
            self.assertEqual(int(noon["available_detectors"]), 2)
            self.assertEqual(int(noon["active_detectors"]), 2)
            self.assertEqual(int(noon["event_count"]), 5)
            self.assertAlmostEqual(float(noon["max_b_cdm2"]), 1000.0)
            midnight = group0[group0["minute_of_day"] == 0].iloc[0]
            self.assertFalse(bool(midnight["is_daylight"]))
            self.assertEqual(int(midnight["available_detectors"]), 0)
            self.assertTrue(np.isnan(float(midnight["min_theta_view_deg"])))
            # Empty daylight minutes keep the group denominator.
            empty = group0[group0["minute_of_day"] == 700].iloc[0]
            self.assertTrue(bool(empty["is_daylight"]))
            self.assertEqual(int(empty["available_detectors"]), 2)
            self.assertEqual(int(empty["active_detectors"]), 0)
            self.assertTrue(np.isnan(float(empty["min_theta_view_deg"])))

    def test_month_hour_exposure_rate(self):
        mask = make_mask()
        sparse = make_sparse()
        groups = make_groups()
        frame = materialize_month_hour(
            sparse, groups, mask, "P1_test_lat35", "FLR-TEST")
        self.assertFalse(frame.empty)
        group0 = frame[(frame["group_id"] == 0) & (frame["hour"] == 10)]
        self.assertEqual(len(group0), 2, "term-day and non-term-day rows")
        term = group0[group0["is_cn24_term_day"] == 1].iloc[0]
        self.assertEqual(int(term["daylight_minutes"]), 60)
        self.assertEqual(int(term["active_detector_minutes"]), 2)
        self.assertEqual(int(term["available_detector_minutes"]), 120)
        self.assertAlmostEqual(float(term["exposure_rate"]), 2.0 / 120.0)

    def test_dense_csv_resume_appends_missing_groups(self):
        mask = make_mask()
        sparse = make_sparse()
        groups = make_groups()
        with tempfile.TemporaryDirectory() as directory:
            output = os.path.join(directory, "dense.csv")
            materialize_dense(
                sparse, groups.iloc[:1], mask, output, "csv",
                "P1_test_lat35", "FLR-TEST")
            partial = sum(1 for _ in open(output, encoding="utf-8")) - 1
            self.assertEqual(partial, len(mask))
            rows = materialize_dense(
                sparse, groups, mask, output, "csv",
                "P1_test_lat35", "FLR-TEST", resume=True)
            total = sum(1 for _ in open(output, encoding="utf-8")) - 1
            self.assertEqual(total, rows)
            self.assertEqual(total, len(mask) * len(groups))

    def test_empty_min_theta_reads_as_nan(self):
        sparse = make_sparse()
        sparse.loc[0, "min_theta_view_deg"] = np.nan
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "sparse.csv")
            sparse.to_csv(path, index=False, na_rep="")
            frame = read_table(path, kind="sparse")
            self.assertTrue(np.isnan(frame.loc[0, "min_theta_view_deg"]))

    def test_convert_csv_to_parquet(self):
        sparse = make_sparse()
        with tempfile.TemporaryDirectory() as directory:
            csv_path = os.path.join(directory, "sparse.csv")
            parquet_path = os.path.join(directory, "sparse.parquet")
            sparse.to_csv(csv_path, index=False, na_rep="")
            frame = read_table(csv_path, kind="sparse")
            self.assertEqual(len(frame), 2)
            frame.to_parquet(parquet_path, index=False)
            again = read_table(parquet_path, kind="sparse")
            self.assertEqual(len(again), 2)
            self.assertAlmostEqual(float(again["max_b_cdm2"].iloc[0]), 1000.0)

    def test_convert_remove_source(self):
        from flare_export.cli import main

        sparse = make_sparse()
        with tempfile.TemporaryDirectory() as directory:
            csv_path = os.path.join(directory, "sparse.csv")
            parquet_path = os.path.join(directory, "sparse.parquet")
            sparse.to_csv(csv_path, index=False, na_rep="")
            status = main([
                "convert", "--input", csv_path, "--out", parquet_path,
                "--remove-source",
            ])
            self.assertEqual(status, 0)
            self.assertFalse(os.path.exists(csv_path))
            self.assertTrue(os.path.exists(parquet_path))
            again = read_table(parquet_path, kind="sparse")
            self.assertEqual(len(again), 2)


if __name__ == "__main__":
    unittest.main()

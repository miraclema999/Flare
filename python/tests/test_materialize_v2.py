from __future__ import annotations

import hashlib
import json
import os
import tempfile
import unittest
from pathlib import Path

import numpy as np
import pandas as pd

from flare_export.cli import main
from flare_export.materialize_v2 import (
    materialize_dense_v2,
    materialize_month_hour_v2,
)
from flare_export.schema import COVERAGE_COLUMNS, SPARSE_COLUMNS_V2
from test_materialize import make_groups, make_mask


def sha256_file(path: str) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        for chunk in iter(lambda: stream.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def make_sparse_v2() -> pd.DataFrame:
    base = {name: 0 for name in SPARSE_COLUMNS_V2}
    base.update(
        {
            "scenario_id": "P1_test_lat35",
            "run_id": "FLR-TEST",
            "prototype": "P1",
            "material": "lowe_16",
            "latitude": 35.0,
            "rho_normal": 0.16,
            "group_id": 0,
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
            "available_detectors": 2,
        }
    )
    active = dict(
        base,
        catalog_time_index=10,
        hour=10,
        minute=0,
        minute_of_day=600,
        active_detectors=2,
        event_count=5,
        mean_lv_cie40_cdm2=300.0,
        max_lv_cie40_cdm2=300.0,
        covered_minutes=1.0,
        coverage_status=0,
    )
    computed_zero = dict(
        base,
        catalog_time_index=11,
        hour=10,
        minute=1,
        minute_of_day=601,
        active_detectors=0,
        event_count=0,
        mean_lv_cie40_cdm2=0.0,
        max_lv_cie40_cdm2=0.0,
        covered_minutes=1.0,
        coverage_status=0,
    )
    return pd.DataFrame([active, computed_zero], columns=SPARSE_COLUMNS_V2)


def make_coverage() -> pd.DataFrame:
    rows = []
    for index, minute in [(10, 0), (11, 1), (13, 3)]:
        rows.append({
            "catalog_time_index": index,
            "date": "2001-06-21",
            "year": 2001,
            "month": 6,
            "day": 21,
            "day_of_year": 172,
            "hour": 10,
            "minute": minute,
            "minute_of_day": 600 + minute,
            "time_basis": 2,
            "covered_minutes": 1.0,
            "hoy": 9.0 + index / 60.0,
        })
    return pd.DataFrame(rows, columns=COVERAGE_COLUMNS)


def make_run_metadata() -> dict:
    return {
        "schema_version": "flare.run_metadata.v1",
        "rule_version": "1.11.0-r3",
        "run_id": "FLR-TEST",
        "scenario_id": "P1_test_lat35",
        "time_basis": 2,
        "prototype": "P1",
        "material": "lowe_16",
        "latitude": 35.0,
        "rho_normal": 0.16,
        "period": {
            "preset": 0,
            "months": [],
            "days": [],
            "hours": [10],
            "min_altitude": 0.0,
            "min_altitude_auto": False,
        },
        "export_window": {
            "start_day_index": -1,
            "end_day_index": -1,
            "min_altitude_degrees": 0.0,
        },
    }


class MaterializeV2Tests(unittest.TestCase):
    def test_missing_is_not_computed_zero(self):
        sparse = make_sparse_v2()
        groups = make_groups()
        mask = make_mask()
        with tempfile.TemporaryDirectory() as folder:
            output = str(Path(folder) / "dense.parquet")
            count = materialize_dense_v2(
                sparse, groups, mask, output, "parquet", "P1_test_lat35", "FLR-TEST"
            )
            self.assertEqual(count, 4 * 1440)
            dense = pd.read_parquet(output)
        first = dense[(dense.group_id == 0) & (dense.minute_of_day == 600)].iloc[0]
        second = dense[(dense.group_id == 0) & (dense.minute_of_day == 601)].iloc[0]
        missing = dense[(dense.group_id == 0) & (dense.minute_of_day == 602)].iloc[0]
        self.assertEqual(first.mean_lv_cie40_cdm2, 300.0)
        self.assertEqual(first.coverage_status, 0)
        self.assertEqual(second.mean_lv_cie40_cdm2, 0.0)
        self.assertEqual(second.coverage_status, 0)
        self.assertEqual(missing.coverage_status, 1)
        self.assertTrue(np.isnan(missing.mean_lv_cie40_cdm2))
        other = dense[dense.group_id == 1]
        self.assertTrue((other.coverage_status == 1).all())
        self.assertTrue(other.mean_lv_cie40_cdm2.isna().all())

    def test_month_hour_weights_and_keeps_incomplete_status(self):
        sparse = make_sparse_v2()
        groups = make_groups()
        mask = make_mask()
        result = materialize_month_hour_v2(
            sparse, groups, mask, "P1_test_lat35", "FLR-TEST"
        )
        row = result[(result.group_id == 0) & (result.hour == 10)].iloc[0]
        self.assertEqual(row.mean_lv_cie40_cdm2, 150.0)
        self.assertEqual(row.peak_lv_cie40_cdm2, 300.0)
        self.assertEqual(row.coverage_status, 1)
        self.assertEqual(row.covered_minutes, 2.0)

    def test_coverage_distinguishes_unselected_missing_zero_and_rough(self):
        sparse = make_sparse_v2()
        rough = dict(sparse.iloc[1])
        rough.update({
            "catalog_time_index": 13,
            "minute": 3,
            "minute_of_day": 603,
            "active_detectors": 0,
            "event_count": 0,
            "coverage_status": 3,
            "rough_coverage": 2,
            "mean_lv_cie40_cdm2": np.nan,
            "max_lv_cie40_cdm2": np.nan,
            "max_b_cdm2": np.nan,
        })
        sparse = pd.concat([sparse, pd.DataFrame([rough])], ignore_index=True)
        mask = make_mask(1)
        with tempfile.TemporaryDirectory() as folder:
            output = str(Path(folder) / "dense.parquet")
            materialize_dense_v2(
                sparse, make_groups(), mask, output, "parquet", "P1_test_lat35", "FLR-TEST",
                make_coverage(), make_run_metadata(),
            )
            dense = pd.read_parquet(output)
        group0 = dense[dense.group_id == 0].set_index("minute_of_day")
        self.assertEqual(int(group0.loc[600, "coverage_status"]), 0)
        self.assertEqual(int(group0.loc[601, "coverage_status"]), 0)
        self.assertEqual(int(group0.loc[601, "available_detectors"]), 2)
        self.assertEqual(int(group0.loc[602, "coverage_status"]), 1)
        self.assertTrue(np.isnan(group0.loc[602, "mean_lv_cie40_cdm2"]))
        self.assertEqual(int(group0.loc[603, "coverage_status"]), 3)
        self.assertEqual(int(group0.loc[603, "rough_coverage"]), 2)
        self.assertTrue(np.isnan(group0.loc[603, "mean_lv_cie40_cdm2"]))
        self.assertEqual(int(group0.loc[700, "coverage_status"]), 2)
        self.assertEqual(int(group0.loc[0, "coverage_status"]), 2)
        group1 = dense[dense.group_id == 1].set_index("minute_of_day")
        self.assertEqual(int(group1.loc[600, "available_detectors"]), 3)
        self.assertEqual(int(group1.loc[600, "event_count"]), 0)
        self.assertEqual(group1.loc[600, "group_code"], "P1_EW_W")

    def test_empty_sparse_uses_coverage_and_month_hour_status_precedence(self):
        sparse = make_sparse_v2().iloc[0:0]
        mask = make_mask(1)
        groups = make_groups()
        coverage = make_coverage()
        metadata = make_run_metadata()
        with tempfile.TemporaryDirectory() as folder:
            output = str(Path(folder) / "dense.parquet")
            count = materialize_dense_v2(
                sparse, groups, mask, output, "parquet", "P1_test_lat35", "FLR-TEST",
                coverage, metadata,
            )
            self.assertEqual(count, 2 * 1440)
            dense = pd.read_parquet(output)
        self.assertEqual(int(dense.loc[dense.minute_of_day == 600, "event_count"].sum()), 0)
        self.assertEqual(
            set(dense.loc[dense.minute_of_day == 600, "available_detectors"]), {2, 3}
        )
        month_hour = materialize_month_hour_v2(
            sparse, groups, mask, "P1_test_lat35", "FLR-TEST", coverage, metadata
        )
        group0 = month_hour[month_hour.group_id == 0].set_index("hour")
        self.assertEqual(int(group0.loc[10, "coverage_status"]), 1)
        self.assertEqual(int(group0.loc[11, "coverage_status"]), 2)
        mixed = make_sparse_v2()
        rough = dict(mixed.iloc[0])
        rough.update({"minute": 3, "minute_of_day": 603, "coverage_status": 3})
        mixed = pd.concat([mixed, pd.DataFrame([rough])], ignore_index=True)
        month_hour = materialize_month_hour_v2(
            mixed, groups, mask, "P1_test_lat35", "FLR-TEST", coverage, metadata
        )
        self.assertEqual(int(month_hour[month_hour.group_id == 0].set_index("hour").loc[10, "coverage_status"]), 1)

    def test_incompatible_time_basis_is_rejected(self):
        sparse = make_sparse_v2()
        groups = make_groups()
        mask = make_mask()
        mask["time_basis"] = 1
        with self.assertRaisesRegex(ValueError, "time_basis"):
            materialize_month_hour_v2(sparse, groups, mask, "P1", "FLR-TEST")


class CliCoverageTests(unittest.TestCase):
    def test_null_optional_metadata_becomes_nan(self):
        groups = make_groups()
        mask = make_mask()
        coverage = make_coverage()
        metadata = make_run_metadata()
        metadata["latitude"] = None
        metadata["rho_normal"] = None
        with tempfile.TemporaryDirectory() as directory:
            out = os.path.join(directory, "dense.csv")
            materialize_dense_v2(
                pd.DataFrame(columns=SPARSE_COLUMNS_V2), groups, mask, out, "csv",
                "P1_test_lat35", "FLR-TEST", coverage, metadata,
            )
            frame = pd.read_csv(out)
        self.assertTrue(frame["latitude"].isna().all())
        self.assertTrue(frame["rho_normal"].isna().all())

    def test_cli_auto_discovers_sidecars_and_checks_hashes(self):
        with tempfile.TemporaryDirectory() as directory:
            sparse_path = os.path.join(directory, "sparse.csv")
            coverage_path = sparse_path + ".coverage.csv"
            metadata_path = sparse_path + ".run.json"
            mask_path = os.path.join(directory, "mask.csv")
            out_path = os.path.join(directory, "month_hour.csv")
            manifest_path = out_path + ".manifest.json"
            make_sparse_v2().to_csv(sparse_path, index=False)
            make_coverage().to_csv(coverage_path, index=False)
            make_mask(1).to_csv(mask_path, index=False)
            metadata = make_run_metadata()
            metadata["files"] = {
                "coverage_sha256": sha256_file(coverage_path),
                "sparse_sha256": sha256_file(sparse_path),
            }
            with open(metadata_path, "w", encoding="utf-8") as stream:
                json.dump(metadata, stream)

            code = main([
                "materialize", "--sparse", sparse_path,
                "--calendar-mask", mask_path, "--out", out_path,
                "--mode", "month_hour", "--manifest", manifest_path,
            ])
            self.assertEqual(code, 0)
            self.assertTrue(Path(out_path).exists())
            with open(manifest_path, "r", encoding="utf-8") as stream:
                manifest = json.load(stream)
            self.assertEqual(
                manifest["coverage"]["sha256"], metadata["files"]["coverage_sha256"]
            )
            self.assertEqual(manifest["rule_version"], "1.11.0-r3")

            metadata["files"]["coverage_sha256"] = "0" * 64
            with open(metadata_path, "w", encoding="utf-8") as stream:
                json.dump(metadata, stream)
            with self.assertRaisesRegex(SystemExit, "coverage sidecar SHA-256"):
                main([
                    "materialize", "--sparse", sparse_path,
                    "--calendar-mask", mask_path, "--out", out_path,
                    "--mode", "month_hour", "--manifest", manifest_path,
                ])


if __name__ == "__main__":
    unittest.main()

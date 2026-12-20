"""Group metadata discovery and validation."""

from __future__ import annotations

from pathlib import Path
from typing import Optional

import pandas as pd

from .schema import GROUP_COLUMNS, read_groups

DOMAIN_NAMES = {
    0: "FACADE_WINDOW",
    1: "STATIONARY_PLAZA",
    2: "DRIVER_ROAD",
}

RECEPTOR_TYPE_NAMES = {
    0: "WINDOW",
    1: "PLAZA",
    2: "ROAD_FLAT",
    3: "ROAD_SLOPE",
}


def sidecar_path(sparse_path: str) -> Path:
    path = Path(sparse_path)
    return path.with_name(path.stem + ".groups.csv")


def load_groups(sparse: pd.DataFrame, groups_path: Optional[str]) -> pd.DataFrame:
    """Load the sidecar when given, otherwise infer it from sparse rows."""
    if groups_path is not None:
        frame = read_groups(groups_path)
    else:
        frame = infer_groups(sparse)
    validate_groups(frame, sparse)
    return frame


def infer_groups(sparse: pd.DataFrame) -> pd.DataFrame:
    if sparse.empty:
        raise ValueError("sparse table is empty; pass --groups with the sidecar CSV")
    rows = []
    for group_id, chunk in sparse.groupby("group_id", sort=True):
        first = chunk.iloc[0]
        code = first.get("group_code", f"group_{group_id}")
        name = first.get("group_name", "")
        rows.append(
            {
                "group_id": int(group_id),
                "group_code": "" if pd.isna(code) else str(code),
                "group_name": "" if pd.isna(name) else str(name),
                "receptor_domain": int(first.get("receptor_domain", 0)),
                "receptor_type": int(first.get("receptor_type", 0)),
                "group_detector_count": int(
                    chunk["group_detector_count"].max()
                ),
            }
        )
    frame = pd.DataFrame(rows, columns=GROUP_COLUMNS)
    return frame.sort_values("group_id").reset_index(drop=True)


def validate_groups(groups: pd.DataFrame, sparse: pd.DataFrame) -> None:
    if groups.empty:
        raise ValueError("group table is empty")
    ids = groups["group_id"].to_numpy()
    if ids.min() < 0 or ids.max() != len(ids) - 1:
        raise ValueError("group_id values must be contiguous 0..group_count-1")
    counts = groups["group_detector_count"].to_numpy()
    if (counts <= 0).any():
        raise ValueError("every group must declare at least one detector")
    for name, source in (
        ("receptor_domain", DOMAIN_NAMES),
        ("receptor_type", RECEPTOR_TYPE_NAMES),
    ):
        for value in groups[name].unique():
            if int(value) not in source:
                raise ValueError(f"{name} {value} is not a known enum value")
    if not sparse.empty:
        sparse_groups = set(int(value) for value in sparse["group_id"].unique())
        missing = sparse_groups - set(int(value) for value in ids)
        if missing:
            raise ValueError(f"sparse rows use undeclared group ids: {sorted(missing)}")
        declared = groups.set_index("group_id")["group_detector_count"]
        for group_id, chunk in sparse.groupby("group_id"):
            observed = int(chunk["group_detector_count"].max())
            if observed != int(declared.loc[int(group_id)]):
                raise ValueError(
                    f"group {group_id} declares {int(declared.loc[int(group_id)])} "
                    f"detectors but the sparse rows say {observed}"
                )

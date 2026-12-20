"""Offline materialiser for Flare 1.9.2 group-minute exports."""

from .schema import SCHEMA_VERSION, read_table, write_table

__all__ = ["SCHEMA_VERSION", "read_table", "write_table"]

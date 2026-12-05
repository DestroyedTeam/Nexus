"""Report export pipeline.

Reads an orders CSV export and writes one JSON object per line (JSONL).

Modules
-------
``parser``   -- CSV -> records (rows)
``exporter`` -- records -> JSONL lines
``cli``      -- ``python3 -m src.cli --input FILE [--output FILE] [--summary]``
"""

__all__ = ["parser", "exporter", "cli"]

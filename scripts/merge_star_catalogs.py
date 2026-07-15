#!/usr/bin/env python3
"""Merge and trim the two HYG-derived catalogs into a compact runtime CSV.

Reads:
  assets/catalogs/hygdata_v42_dist_sort.csv  (~200 rows, closest)
  assets/catalogs/hygdata_v42_mag_sort.csv   (~500 rows, brightest)

Writes:
  assets/catalogs/stars.csv  (columns: ra_hours,dec_deg,mag,ci)

Deduplication by HYG `id`. Skips the Sun row (id == "0") and any row
missing a B-V color index (`ci`).
"""

from __future__ import annotations

import csv
import sys
from pathlib import Path


def load(path: Path) -> list[dict[str, str]]:
    with path.open(newline="") as f:
        return list(csv.DictReader(f))


def main() -> int:
    repo_root = Path(__file__).resolve().parent.parent
    catalogs = repo_root / "assets" / "catalogs"
    closest_path = catalogs / "hygdata_v42_dist_sort.csv"
    brightest_path = catalogs / "hygdata_v42_mag_sort.csv"
    out_path = catalogs / "stars.csv"

    closest = load(closest_path)
    brightest = load(brightest_path)

    merged: dict[str, dict[str, str]] = {}
    for row in closest + brightest:
        sid = row.get("id", "").strip()
        if not sid or sid == "0":
            continue
        # First occurrence wins; both source files use identical HYG rows for shared ids.
        merged.setdefault(sid, row)

    kept: list[tuple[float, float, float, float]] = []
    dropped_no_ci = 0
    for row in merged.values():
        ci_raw = row.get("ci", "").strip()
        if not ci_raw:
            dropped_no_ci += 1
            continue
        try:
            ra = float(row["ra"])
            dec = float(row["dec"])
            mag = float(row["mag"])
            ci = float(ci_raw)
        except (KeyError, ValueError):
            dropped_no_ci += 1
            continue
        kept.append((ra, dec, mag, ci))

    with out_path.open("w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["ra_hours", "dec_deg", "mag", "ci"])
        for ra, dec, mag, ci in kept:
            w.writerow([f"{ra:.6g}", f"{dec:.6g}", f"{mag:.6g}", f"{ci:.6g}"])

    print(
        f"brightest: {len(brightest)}, closest: {len(closest)}, "
        f"deduped: {len(merged)}, dropped_no_ci: {dropped_no_ci}, "
        f"final: {len(kept)}"
    )
    print(f"wrote {out_path.relative_to(repo_root)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

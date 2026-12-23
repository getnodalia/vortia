#!/usr/bin/env python3
"""Compare Eggers' jet computed by Vortia with the measured speed on the axis.

    compare.py CELLS.csv [--level 1]

CELLS.csv comes from `vortia export CASE csv CELLS.csv`; `--level` is the one given to
make_case.py. Prints the table and the mean difference, in points of the exit speed.
"""

import argparse
import csv
import sys
from pathlib import Path

from make_case import CELLS, RADIUS, SPEED


def measured():
    path = Path(__file__).resolve().parent / "reference/axis_speed.csv"
    with path.open(encoding="utf-8") as lines:
        rows = csv.DictReader(line for line in lines if not line.startswith("#"))
        return [(float(row["x_over_r1"]), float(row["u_over_u1"])) for row in rows]


def axis(path, level):
    """x over the exit radius and u over the exit speed in the row of cells on the axis."""
    along, inside, outside = (int(n * level) for n in CELLS)
    with open(path, encoding="utf-8") as lines:
        rows = list(csv.DictReader(lines))
    if len(rows) != along * (inside + outside):
        sys.exit(f"{path} has {len(rows)} cells: not the mesh of --level {level}")
    return [(float(row["x"]) / RADIUS, float(row["U_x"]) / SPEED) for row in rows[:along]]


def at(line, station):
    for (x0, u0), (x1, u1) in zip(line, line[1:]):
        if x0 <= station <= x1:
            return u0 + (u1 - u0) * (station - x0) / (x1 - x0)
    sys.exit(f"the mesh does not reach x/r1 = {station}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("cells")
    parser.add_argument("--level", type=float, default=1.0)
    options = parser.parse_args()
    line = axis(options.cells, options.level)
    differences = []
    print("  x/r1  measured  computed  difference")
    for station, expected in measured():
        value = at(line, station)
        differences.append(value - expected)
        print(f"{station:6.2f}  {expected:8.3f}  {value:8.3f}  {value - expected:+10.3f}")
    core = next((x for x, u in line if x > 3 and u < 0.99), None)
    print("core (u/u1 = 0.99) ends at x/r1 = " + (f"{core:.1f}" if core else "none"))
    mean = sum(abs(d) for d in differences) / len(differences)
    print(f"mean absolute difference {mean:.3f}, largest {max(map(abs, differences)):.3f}")


if __name__ == "__main__":
    main()

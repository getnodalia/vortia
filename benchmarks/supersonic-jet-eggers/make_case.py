#!/usr/bin/env python3
"""Write Eggers' Mach 2.22 jet as a Vortia case.

    make_case.py DIR [--model SpalartAllmaras|kOmegaSST] [--compressibility Wilcox|SuzenHoffmann]
                 [--flux Kurganov|HLLC] [--level 1]

The fields, the gas and the schemes are the files in `case/`; this adds the mesh, which opens
downstream with the jet, and the start: a column of jet as wide as the exit. `--level 0.5` halves
the cells in each direction.
"""

import argparse
import math
import shutil
import sys
from pathlib import Path

RADIUS = 0.0127889  # exit radius, m (0.5035 in)
SPEED, TEMPERATURE, STILL = 538.0, 147.2, 292.0  # m/s, K, K
HALF_ANGLE = math.radians(2.5)
CELLS = (260, 36, 110)  # along x, inside the jet's block, outside it


def expansion(length, first, cells):
    """Last cell over first cell so that `cells` cells starting at `first` fill `length`."""
    low, high = 1.0000001, 2.0
    for _ in range(200):
        ratio = (low + high) / 2
        if first * (ratio**cells - 1) / (ratio - 1) > length:
            high = ratio
        else:
            low = ratio
    return ratio ** (cells - 1)


def header(name):
    return f"FoamFile {{ version 2.0; format ascii; class dictionary; object {name}; }}\n"


def mesh(level):
    along, inside, outside = (int(n * level) for n in CELLS)
    r, length, top, jet = RADIUS, 140 * RADIUS, 40 * RADIUS, 8 * RADIUS
    cos, sin = math.cos(HALF_ANGLE), math.sin(HALF_ANGLE)
    points = []
    for x, inner in ((0, r), (length, jet)):
        points.append((x, 0, 0))
        points += [(x, h * cos, side * h * sin) for h in (inner, top) for side in (-1, 1)]
    vertices = "\n    ".join(f"({x!r} {y!r} {z!r})" for x, y, z in points)
    gx = expansion(length, 0.03 * r / level, along)
    near = 1 / expansion(r, 0.01 * r / level, inside)
    lip = expansion(top - r, 0.01 * r / level, outside)
    end = expansion(top - jet, jet / inside, outside)
    x4 = f"{gx!r} {gx!r} {gx!r} {gx!r}"
    return header("blockMeshDict") + f"""scale 1;
vertices
(
    {vertices}
);
blocks
(
    hex (0 5 6 1 0 5 7 2) ({along} {inside} 1) edgeGrading ({x4} {near!r} 1 1 {near!r} 1 1 1 1)
    hex (1 6 8 3 2 7 9 4) ({along} {outside} 1) edgeGrading ({x4} {lip!r} {end!r} {end!r} {lip!r} 1 1 1 1)
);
edges ();
boundary
(
    inlet {{ type patch; faces ((0 1 2 0)); }}
    farfield {{ type patch; faces ((1 3 4 2) (3 8 9 4)); }}
    outlet {{ type patch; faces ((5 7 6 5) (6 7 9 8)); }}
    wedgeFront {{ type wedge; faces ((0 5 6 1) (1 6 8 3)); }}
    wedgeBack {{ type wedge; faces ((0 2 7 5) (2 4 9 7)); }}
    axis {{ type empty; faces ((0 5 5 0)); }}
);
mergePatchPairs ();
"""


def start():
    return header("setFieldsDict") + f"""defaultFieldValues
(
    volScalarFieldValue T {STILL!r}
    volVectorFieldValue U (0 0 0)
);
regions
(
    boxToCell
    {{
        box (-1 -1 -1) (99 {RADIUS * math.cos(HALF_ANGLE)!r} 1);
        fieldValues ( volScalarFieldValue T {TEMPERATURE!r} volVectorFieldValue U ({SPEED!r} 0 0) );
    }}
);
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("case", type=Path)
    parser.add_argument(
        "--model", choices=("SpalartAllmaras", "kOmegaSST"), default="SpalartAllmaras"
    )
    parser.add_argument(
        "--compressibility",
        choices=("Wilcox", "SuzenHoffmann"),
        help="kOmegaSST with the extra dissipation of compressible eddies",
    )
    parser.add_argument("--flux", choices=("Kurganov", "HLLC"), default="Kurganov")
    parser.add_argument("--level", type=float, default=1.0)
    options = parser.parse_args()
    if not 0.25 <= options.level <= 4:
        sys.exit("--level goes from 0.25 to 4")
    if options.case.exists():
        sys.exit(f"{options.case} already exists")
    model = f"{options.model};"
    if options.compressibility:
        if options.model != "kOmegaSST":
            sys.exit("--compressibility goes with --model kOmegaSST")
        model += "\n    kOmegaSSTCoeffs { compressibilityEffects %s; }" % options.compressibility
    shutil.copytree(Path(__file__).resolve().parent / "case", options.case)
    turbulence = options.case / "constant/turbulenceProperties"
    turbulence.write_text(turbulence.read_text().replace("SpalartAllmaras;", model))
    schemes = options.case / "system/fvSchemes"
    text = schemes.read_text()
    schemes.write_text(text.replace("Kurganov;", f"{options.flux};"))
    (options.case / "system/blockMeshDict").write_text(mesh(options.level))
    (options.case / "system/setFieldsDict").write_text(start())


if __name__ == "__main__":
    main()

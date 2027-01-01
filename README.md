<div align="center">
  <a href="https://getnodalia.com">
    <img src="https://raw.githubusercontent.com/getnodalia/nodalia-web/main/assets/brand/nodalia-wordmark-badge.svg" width="150" alt="Nodalia">
  </a>
  <br><br>
  <img src="resources/icons/vortia.png" width="192" alt="Vortia">
  <h1>Vortia</h1>
  <p><strong>The CFD simulation application of the Nodalia suite.</strong></p>

  <p>
    <img src="https://img.shields.io/badge/version-0.25.0-3D9BFF" alt="Version 0.25.0">
    <img src="https://img.shields.io/badge/status-experimental-orange" alt="Experimental">
    <img src="https://img.shields.io/badge/platform-macOS%20arm64%20%7C%20Linux%20x86__64-5E81AC" alt="macOS arm64 and Linux x86_64">
    <img src="https://img.shields.io/badge/Rust-2024-DEA584?logo=rust&logoColor=white" alt="Rust">
    <a href="./LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-2ea44f" alt="GPL-3.0-or-later"></a>
  </p>

  <p>
    <a href="#overview">Overview</a> ·
    <a href="#screenshots">Screenshots</a> ·
    <a href="#what-it-does">What it does</a> ·
    <a href="#installation">Installation</a> ·
    <a href="#verification">Verification</a> ·
    <a href="#building-from-source">Build</a> ·
    <a href="#project-status">Status</a> ·
    <a href="#documentation">Docs</a> ·
    <a href="#contributing">Contribute</a>
  </p>
</div>

<p align="center">
  <img src="docs/screenshots/hero.webp" width="920" alt="Vortia: a region sketch in light mode behind the flow around a sphere in dark mode">
</p>

---

## Overview

**Vortia** is the CFD simulation application of [Nodalia](https://getnodalia.com): a free desktop
application, from geometry to post-processing, written entirely in Rust, with a
finite-volume CFD engine of its own derived from OpenFOAM's methods, that takes
one workflow from geometry to results: sketch or box → mesh → physics →
supervised run → results, without touching the terminal. It needs no OpenFOAM,
MPI, Python or Gmsh: the engine, the 2D mesher and the interface are Rust.

Since 0.11.0 this is the application the releases ship. The earlier C++/Qt
application and the macOS edition Vortia Native (SwiftUI), which drove OpenFOAM,
were removed from the repository once the Rust version covered everything they did;
their source stays in the git history
([`docs/architecture/rust-only.md`](docs/architecture/rust-only.md)).

Vortia is a Nodalia app maintained by one person. It does not have parity with commercial CFD suites, and it says so: every
limit is listed in
[`docs/KNOWN_LIMITATIONS.md`](docs/KNOWN_LIMITATIONS.md).

> [!IMPORTANT]
> **Vortia is experimental.** Always check convergence, mass balance and mesh
> dependence, and read [`docs/KNOWN_LIMITATIONS.md`](docs/KNOWN_LIMITATIONS.md)
> and [`docs/VALIDATION.md`](docs/VALIDATION.md) before trusting a result. The
> native cases are numerical verification, not validation of a design.

## Screenshots

| | |
|---|---|
| <img src="docs/screenshots/geometry-dark.webp" alt="2D sketch of a nozzle wall with its dimensions, Browser and properties"> | <img src="docs/screenshots/results-speed-dark.webp" alt="Speed field of a jet in the results view"> |
| Geometry: a nozzle wall in the sketch, with its dimensions | Results: speed field of a jet |
| <img src="docs/screenshots/menu-dark.webp" alt="The main menu open over the start page"> | <img src="docs/screenshots/preferences-dark.webp" alt="Preferences: theme and interface size, with every section in the side list"> |
| Main menu: Preferences, Keyboard Shortcuts, About | Preferences: appearance, language, keyboard, solver and more |

| <img src="docs/screenshots/results-airfoil-speed-dark.webp" alt="Speed field around a NACA 2412 airfoil at 8 degrees"> | <img src="docs/screenshots/results-airfoil-pressure-dark.webp" alt="Pressure field around the same airfoil: suction above, stagnation at the nose"> |
| Results: speed around a NACA 2412 at 8° | Results: pressure, with the suction peak over the nose |

| <img src="docs/screenshots/body-wake-dark.webp" alt="Flow around a sphere at Reynolds 1,000,000: the speed on a cut through the middle, with the wake behind the body"> | <img src="docs/screenshots/body-wake-light.webp" alt="The same view in the light theme"> |
| A 3D body: speed on a cut through its middle | The same, in the light theme |

| <img src="docs/screenshots/new-case-dark.webp" alt="New case: a gallery of cards for every kind of case, grouped by what you start from"> | <img src="docs/screenshots/new-case-light.webp" alt="The same gallery in the light theme"> |
| New case: every kind of case on a card with its own drawing | The same, in the light theme |

| <img src="docs/screenshots/cad-sketch-dark.webp" alt="The region editor: ribbon of tools, Browser, canvas with named edges and constraints, properties and status bar"> | <img src="docs/screenshots/cad-part-dark.webp" alt="The part modeller: a NACA wing built on Nodalia's solid kernel, with its features on the left and the flow settings on the right"> |
| The region editor: ribbon, Browser, canvas, dimensions and degrees of freedom | The part modeller: a wing, its features and the flow around it |

| <img src="docs/screenshots/viewer-display-dark.webp" alt="The 3D view of the flow around a sphere, cut through the middle, with what is shown on the left and the colour map on the right"> |
| The 3D view: what is shown and measured on the left, the colour map on the right, time underneath |

The sphere pictures come from `vortia new body DIR sphere.stl`, a 1 m sphere in a 1 m/s stream
of water (Re 1,000,000, Spalart-Allmaras), and `vortia solve DIR` (23 252 cells, run to 3 000
iterations: the mass balance closes, the residuals stay above the target). The jet's results view shows `vortia new jet DIR` stopped at 500 iterations; the sketch
is the rounded-throat nozzle template. The airfoil pictures come from
`vortia new airfoil DIR naca=2412 alpha=8` and `vortia solve DIR` (about three minutes on one
core: 30 720 cells, run to 4 000 iterations, C_L 1.08, C_D 0.0119, residuals above the
target, one mesh, no validation). `geometry-light.webp` and
`results-speed-light.webp` are the same views in light mode. These are interface
captures, not validation: see [`docs/VALIDATION.md`](docs/VALIDATION.md).

## What it does

| Area | Vortia 0.18.0 | Evidence |
|---|---|---|
| Geometry | Rectangular domains, planar and axisymmetric nozzles, a region drawn on a canvas (lines, arcs, dimensions, saved sketch); STL, OBJ, PLY, glTF, STEP (assemblies included) and DXF files read, with a report and repair of surfaces that are not watertight; a part modelled in the app on Nodalia's solid kernel (primitives, outlines, NACA wings, boolean operations, rounds and chamfers picked with the mouse on the edges, an outline drawn with the sketch editor) saved as `.vortia-part` and exported to STL and STEP; Fluent `.cas.h5` viewing | Software tests |
| Meshing | Structured block meshes with grading, checked against `blockMesh`; its own 2D mesher for a drawn region; an octree mesher for flow around a closed 3D body, with optional prism layers over the wall and one wall patch per named part (sphere at Re 100 is 1–4 % above the published drag, and the layers do not remove the excess), and for the flow inside a part with its inlets, outlets and symmetry planes, whose space can be taken out of the solid part when its openings are in flat faces; Fluent `.msh` and `.cas.h5` import | Compared with OpenFOAM v1912 |
| Incompressible laminar | Transient `icoFoam` and `pimpleFoam` (second order in time, adaptive step, force history with `vortia history`) and steady `simpleFoam` | Poiseuille, Ghia cavity; Taylor–Green vortex within 0.04 %; the wake of a cylinder at Re = 100 sheds within 1.2 % of the published Strouhal number |
| RANS turbulence | Steady k-ω SST and Spalart–Allmaras with wall functions; NACA 4-digit airfoils with C_L, C_D, C_m, C_p and C_f | Flat plate against a correlation, `simpleFoam` agreement; NACA 0012 against thin-airfoil theory and NASA's CFL3D up to 15° (k-ω SST within 4.2 %; Spalart–Allmaras C_D 5–15 % high) |
| Transonic airfoils | NACA, RAE 2822 or a profile from a file, with a far field, Sutherland viscosity and k-ω SST, Spalart–Allmaras or no friction | RAE 2822 at Mach 0.73 with k-ω SST: C_L and C_D within 4 % of the wind tunnel, with a grid-convergence study |
| Turning parts | A frame that turns with the blades (`MRFProperties`) in incompressible flow, steady or in time, and a stirred tank with its torque and power: its 2D section, or the whole of it with a Rushton turbine or pitched blades, with the blades at one position or going past the baffles in time on a sliding mesh; centrifugal fans and pumps, alone or in a spiral casing, with their head and hydraulic efficiency; one passage between blades, or the part of a tank that repeats, instead of all of it | The exact torque between two cylinders within 2 %; the power number of a published turbine 3 to 6 % below its two measurements; the power and flow numbers of a published pitched-blade turbine within 6 % and 2 % of the measured ones; the total head of a published pump wheel within 4 % of the one deduced from its measured velocities. No velocities compared point by point, and no measured efficiency |
| Heat transfer | Passive temperature in `simpleFoam`, laminar and turbulent, with wall heat flux; one period of a flow that repeats itself, such as a bank of tubes; conjugate heat transfer for a solid body that conducts or generates heat in the stream | Heated plate against Pohlhausen (+3.3 %) and the turbulent flat-plate correlation (−13.3 %); a laminar bank of tubes against Beale and Spalding's published values (3 to 7 %); Fluent's mixing elbow in 3D, with the published mean outlet temperature and top speed, and an outer wall around the published one that moves by up to 5 K with the mesh and the model; a heated sphere against theory, not against a reference solver |
| Compressible | `rhoSimpleFoam` for nozzles and jets, natural convection of a Boussinesq fluid | Compared with OpenFOAM v1912 on the same meshes; de Vahl Davis cavity |
| Post-processing | Fields, slices, streamlines, probes, lines, wall quantities, pressure and friction coefficients on the surface (plotted and painted on the body), section analysis with HTML/CSV/JSON report, comparison between runs, CSV and VTK export | Software tests |
| Verification | Three-mesh GCI, flow-rate balance, run diagnostics | Software tests |
| Engineering tools | Thirty-three calculators with engines of their own in Rust (`vortia-eng`): standard atmosphere and airspeeds, isentropic flow, normal and oblique shocks, Prandtl–Meyer expansion, a cone, nozzles, Fanno and Rayleigh flow, the rocket equation, a Hohmann transfer, a thin airfoil, a finite wing, convection over a plate and a cylinder, a pipe and a pin fin, pipe losses, open channels and water hammer, and the beam, column, section, stress, shaft, vessel, spring and thermal-stress tools; on Home and as `vortia calc` | Textbook tables and hand calculations, 106 tests; not a reference solver |
| Structures | Plane beams, frames and trusses on an engine of their own in Rust (`vortia-struct`, direct stiffness method, Euler–Bernoulli members): supports, springs and settlements, end hinges, point, distributed, trapezoidal and moment loads, and reactions with a global equilibrium check; axial, shear, bending-moment and deflection diagrams drawn over the structure, with a probe on every member, member extremes and stresses against yield, a catalogue of 39 rolled sections (IPE, HEA, HEB), eight worked examples and a plain-text `.vor` format; on Home and as `vortia struct`. Eleven more calculators for beams, columns, sections, stress, shafts, vessels, springs and thermal stress | Closed-form results of structural analysis (simple, fixed, propped and continuous beams, a truss by the method of joints, a settling support) and textbook values, 14 solver tests; not a reference solver |
| Heat | Heat conduction in a plate, with or without a hole, steady or in time, on a finite-element engine of its own in Rust (`vortia-fem`, linear triangles on the own mesher, θ-method in time): fixed temperature, heat flux, convection or insulation on every line, a volumetric heat source, six materials or a custom one, a heat balance that must close; the temperature drawn as a smooth colour map with the conditions on the plate, heat-flow arrows, a probe, a hole you drag and a player for the time run; five worked examples; on Home | Closed-form conduction (slab, source, series resistances, hollow cylinder, lumped cooling, semi-infinite solid), 10 solver tests; not a reference solver |

Not available: LES/DES, radiation, multiphase, combustion,
moving meshes, IGES import, remote or HPC runs,
the results of Fluent `.dat.h5` files, and parallel runs. The
full table, with what "evidence" means, is in the capability matrix.

## Installation

Packages are published on the [Releases page](https://github.com/getnodalia/vortia/releases).

| System | File | Requirements |
|---|---|---|
| macOS | `Vortia-<version>-macos-arm64.dmg` | Apple Silicon. Ad-hoc signed and not notarised: the first time, right-click → Open |
| Linux | `Vortia-<version>-linux-x86_64.AppImage` | x86_64, glibc 2.35 or later. Give it execute permission and open it |
| Linux | `Vortia-<version>-linux-x86_64.tar.gz` | The app and the `vortia` command-line tool, without an AppImage |

Each file has its SHA-256 sum in a `.sha256` file. The AppImage needs FUSE
(`fusermount`); without it, run it with `--appimage-extract-and-run`. The app
checks for updates once a day and from its menu.

## Command line

`vortia` makes, runs and inspects cases without the interface: `vortia new`,
`vortia solve`, `vortia probe`, `vortia sample`, `vortia around`, `vortia patch`, `vortia flux`,
`vortia wall`, `vortia solid`, `vortia streamline`, `vortia nozzle`, `vortia export`. `vortia help` lists them.

### Workbench archives and Fluent data

Open a `.dat.h5` file directly to view the first supported scalar. Keep its referenced
`.cas.h5` in the same folder. Ambiguous names and symbolic links are rejected.

Keep the `.wbpj` file and its companion `_files` directory together. Open the project,
select a readable Fluent case and choose a saved cell field. **Save CSV** creates
a file beside the data file, for example `step.dat.SV_P.csv`. Use the CLI to choose
a different destination, including when the project directory is read-only.

```sh
vortia workbench --verify-archive project.wbpj
vortia workbench --export-csv hex.cas.h5 step.dat.h5 SV_P pressure.csv
vortia workbench --export-table hex.cas.h5 step.dat.h5 archived.csv
```

**All archived scalars to CSV** writes `step.dat.archived.csv` beside the selected
data file. Each row gives the original one-based cell ID, the cell centre computed
by Vortia in mesh units (x and y in 2D, plus z in 3D), and supported archived
scalars in alphabetical order. These are imported values. No solver runs.
The table rejects invalid cell volumes, incomplete columns and more than
33,554,432 scalar values. Use single-field export for larger datasets.

The case and data must be in the same folder and the case name must match the
reference in the data. The reader accepts single-partition floating-point cell
scalars under `/results/1/phase-1/cells`. CSV rows use one-based cell IDs and
the original stored values without display rounding or unit conversion. Existing
outputs are never overwritten. Verification checks archive readability only.
Opening an archive does not apply Fluent solver settings or run journals.

## AI assistant

The button beside the search opens a chat that works in the window: it builds and solves plane
frames and trusses, heat and stress studies of plates and solids, and flow cases (channels, airfoils, nozzles,
jets, a region or a body drawn or read from a file), waits for the results, reads them and looks at
the picture. Each change is one step that can be undone. It needs an AI provider of your own, set in
Preferences › AI assistant.

Another program can use the same tools over [MCP](https://modelcontextprotocol.io). Turn on access
for other programs in that page and register `vortia-app --mcp` in the program:

```json
{ "mcpServers": { "vortia": { "command": "/path/to/vortia-app", "args": ["--mcp"] } } }
```

It is off until you turn it on, listens only on your own computer and works on the open window.
Check the numbers it gives you as you would check your own.

## Verification

The verification cases (Poiseuille, Ghia cavity, Blasius, turbulent flat plate,
three-mesh GCI) run in `cargo test`; their tolerances are in
[`docs/VALIDATION.md`](docs/VALIDATION.md). A case that finishes is not a
verified case: only those compared against their reference within a tolerance
set beforehand count.

## Building from source

**Stack:** Rust (stable, edition 2024) · egui · `nodalia-theme`

```sh
cargo build --release --manifest-path rust/Cargo.toml -p vortia-app -p vortia-cli
cargo test --manifest-path rust/Cargo.toml
./rust/target/release/vortia-app
```

`rust/packaging/linux/package.sh` and `rust/packaging/macos/package.sh` make the
AppImage, the tarball and the DMG the releases carry.

### Application icon

`resources/icons/vortia.png` (512 px) is the application icon, so the window and the
Dock use the same design. It sits on the Nodalix app grid, like the Colloid icons around it: a
tile of 224/256 with a 16 px margin, a 51.5 px radius and a soft shadow, made
by `packages/app-icon` in nodalia-design. `resources/icons/vortia-macos.png` is the same artwork on the macOS grid, and
`resources/icons/vortia-macos-icon.png` (1024 px) the same at that size, which the macOS
bundle's `Vortia.icns` and the DMG volume use because macOS does not mask app icons.

The icon is the face of Daniel Bernoulli, with the curls of his wig drawn as vortices, part of
the Nodalia icon family. It is an original drawing written in code; no portrait is traced or
copied. Preferences offers two more drawings of the same idea.

### Loading banner

`resources/splash/vortia.jpg` is the picture of the loading banner: the wake vortex of
an agricultural aircraft made visible with coloured smoke, photographed at NASA Langley on 4 May 1990
(public domain; edited by Fir0002; Wikimedia Commons, `Airplane vortex edit.jpg`), 1280 px wide.

## Project status

Version **0.18.0**, experimental. What does not work yet:

- [`docs/KNOWN_LIMITATIONS.md`](docs/KNOWN_LIMITATIONS.md) — engine and application restrictions
- [`docs/ROADMAP.md`](docs/ROADMAP.md) — what comes next
- [`docs/CFD_STUDY.md`](docs/CFD_STUDY.md) — `vortia study`: a DXF to a reproducible potential-flow and RANS comparison with verification and exports
- [`CHANGELOG.md`](CHANGELOG.md) — changes by version; the release notes of each version are in [`docs/release-notes/`](docs/release-notes/README.md)

## Documentation

The project documentation is written in Spanish.

- Architecture: [`docs/architecture/`](docs/architecture/)
- Technical research and licences: [`docs/architecture/research.md`](docs/architecture/research.md)
- Validation: [`docs/VALIDATION.md`](docs/VALIDATION.md)
- Fluent interoperability: [`docs/FLUENT_COMPATIBILITY.md`](docs/FLUENT_COMPATIBILITY.md)

## Contributing

Issues and pull requests are welcome. [`CONTRIBUTING.md`](CONTRIBUTING.md)
sets the rules; the three that are not negotiable:

1. **No façades.** Every feature has real, tested behaviour or is explicitly labelled as not implemented.
2. **Scientific rigour.** No CFD capability is announced without verification or validation documented in `docs/VALIDATION.md`.
3. **No fictitious data** in flows presented as real. Test doubles live only in `tests/`.

## The Nodalia suite

Vortia is one of the applications of [Nodalia](https://getnodalia.com), an independent software
project developed in public by [Daniel Miguel Tejedor](https://danielmigueltejedor.com). It belongs
to the Engineering suite, with Forja, Torno, Circuito, Ábaco and Código.

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE); the dependency compatibility
review is in `docs/architecture/research.md` §8.

## Trademark notice

Vortia is an original brand and implementation, unrelated to ANSYS, Inc.
ANSYS and Fluent are trademarks of their respective owners. OpenFOAM is a
trademark of OpenCFD Ltd; Vortia is not approved or endorsed by OpenCFD.

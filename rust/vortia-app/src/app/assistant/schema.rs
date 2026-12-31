// SPDX-License-Identifier: GPL-3.0-or-later
//! What the model is told: how to work in Vortia, and the shape of every tool.

use nodalia_assistant::ToolSpec;
use serde_json::{Map, Value, json};

/// How to work here. The model reads it once, before the conversation.
pub(super) const GUIDE: &str = r#"You work inside Vortia, an engineering simulator with engines of its own: structures (beams, trusses, frames), heat and stress in plates, stress in solids, fluid flow (CFD) and a set of engineering calculators. The person sees what you make on screen while you make it.

HOW TO WORK
- Take a whole project to its end: choose the model, build it, solve it, look at the numbers and the picture, correct what is wrong and then explain the result. Do not stop at a plan and do not ask for data you can assume: choose sensible engineering values and say which ones you assumed.
- Never state a number you did not get from a tool. Check each result against a hand formula or a calculator when there is one, and say how far apart they are.
- A result has limits. Say what the model leaves out, how fine the mesh was, and whether a flow run converged. When a safety factor is below 1, or a run did not converge, say it first. Do not call anything certified or safe to build.
- When you size something, iterate: change the section, thickness or material and solve again until it meets the limit, then report the one you chose and the one before it.
- Use view after building or solving something, and read the picture before you finish.

STRUCTURES (build_structure, analyse_structure)
The model is plain text, one statement per line, # starts a comment. Units: m, kN, kN·m, mm for sections.
  title Two-span beam
  material S355                     a known steel; or: material Mine e=210 fy=355 rho=7850  (GPa, MPa, kg/m³)
  section IPE300                    a rolled section; or: section R1 rect b=200 h=400 | circle d= | tube d= t= | box b= h= t= | ibeam h= b= tw= tf= r= (mm) | a= i= h= (cm², cm⁴, mm)
  node A 0 0
  node B 6 0
  member AB A B [section=IPE300] [material=S355] [truss] [hinge=start|end|both]
  support A pin                     pin, roller, rollerx, fixed, or the flags ux uy rz; springs kx ky kr (kN/m, kN·m/rad); settlements dx dy (mm) rot (rad)
  mass B m=2500                     kg on a node, for the dynamic analyses
  load node B fx=0 fy=-20 mz=0
  load member AB udl w=-12 [from=1 to=4]
  load member AB trap w1=0 w2=-20 [from= to=]
  load member AB point p=-30 a=2
  load member AB moment m=15 a=3
  load member AB axial q=2          and axialpoint p=10 a=2
Material and section lines come before the members that use them; a member without section= or material= takes the latest. Member loads act along the member's own axes, so a downward load on a beam drawn left to right is negative.
A space frame starts with the line "space" and has three coordinates, with Y up: node A 0 0 0. Supports: pin (ux uy uz), roller (uy), rollerx, rollerz, fixed, or the flags ux uy uz rx ry rz; springs kx ky kz krx kry krz. Members also take roll= in degrees. Loads: load node B fx= fy= fz= mx= my= mz= ; load member AB udl wy=-10 [wx= wz=] [from= to=] [global] ; trap w1y= w2y= ; point py=-30 a=2 [px= pz=] [global].

PLATES AND SOLIDS (study_plate, study_solid, study_results)
A study is solved in the background: call study_results next and it waits. Shapes are in millimetres. A rectangle has its corner at 0,0 and its lines are called bottom, right, top, left, and hole. For any other shape give an outline: a list of vertices in order, each [x, y] or {"at": [x, y], "name": "...", "centre": [cx, cy], "clockwise": true}. The name is of the edge that leaves that vertex; with "centre" the edge is an arc about it, anticlockwise unless told. Edges with the same condition may share a name. Holes are {"centre": [x, y], "radius": r, "name": "bolt"} or {"outline": [...], "name": "slot"}. Names have letters, digits, - and _ only.
Every line or face you do not name in "conditions" is insulated (heat) or free (stress). A stress study needs enough supports to hold the part. A concentrated reading at a fully fixed corner is a singularity of the model, not a real stress: refine once and see whether it settles.

FLOW (create_flow_case, run_case, case_results)
Kinds: channel, heated-pipe and heated-channel (heat between a wall and what flows along it: the Nusselt number), tube-bank and tube-bank-inline (one period of the tubes of a heat exchanger, staggered or in line: heat and pressure drop), stirred-tank (blades that turn in a tank with baffles: torque and power, of a 2D section for each metre of blade, or of the whole tank in 3D with a disc turbine, the one to use when the power itself is asked for; a section without blades nor baffles, the flow between two cylinders), impeller (the wheel of a centrifugal fan or pump, alone or in a spiral casing: torque, power, head and efficiency), mixing-elbow (a pipe with a bend and a thinner one that joins it, two streams that mix, in 3D: Fluent's first tutorial), cavity, enclosure (a closed box of air with a hot wall and a cold one), plate and plate-turbulent (boundary layer), airfoil (NACA four digits, or the coordinates in a file: slow air), airfoil-compressible (the same near the speed of sound, with shocks), nozzle and nozzle-axisymmetric (converging-diverging), jet (a jet out of an orifice), region (flow inside an outline you draw), around (flow around an outline), body (flow around a STEP, STL, OBJ, PLY or glTF file), inside (flow inside one: the closed surface of the space the fluid fills, or the solid part around it with `passage`).
In a region name the edges inlet, outlet, and symmetry where it applies; any other name is a wall. An edge called axis makes it the half section of a body of revolution, solved as a compressible flow.
For inside, "pieces" says which pieces of the surface are inlet, outlet, symmetry or wall; one in a single solid is cut into faces called face-1, face-2… When the file is the solid part itself (a manifold, a valve body, a flanged pipe), give "passage": 1 to take the space inside it, its openings closed as opening-1, opening-2… and its walls wall-1…; an opening is an outlet unless "pieces" says inlet. If you leave "pieces" out, the answer lists them with their area and place: ask the person if it is not clear which are the openings.
Settings are numbers in SI units, except for region and around, whose lengths are in mm:
  channel: length height depth speed viscosity cells-x cells-y
  heated-pipe, heated-channel: diameter (pipe) or height (channel) length speed viscosity prandtl rho-cp (J/(m³ K)) inlet-temperature wall-temperature (K) or heat-flux (W/m², negative cools) y-plus (1, or 30 or more) cells-x; water at 1 m/s by default, turbulence follows from the Reynolds number
  tube-bank, tube-bank-inline: diameter transverse-pitch longitudinal-pitch (m) speed (ahead of the tubes) viscosity prandtl rho-cp bulk-temperature wall-temperature (K) or heat-flux (W/m²) y-plus cells-around; unsteady (1: follows the flow in time and averages it, which takes many minutes; a turbulent bank in line needs it) duration (s) courant; water at a Reynolds number of 100 by default, laminar below 300
  stirred-tank: tank-diameter rotor-diameter shaft-diameter (m) blades (0, or 2 or more) blade-thickness baffles (0, or 2 or more) baffle-width baffle-thickness blade-angle (degrees from the first baffle) rpm (negative turns to the right) viscosity density (kg/m³) y-plus (30 or more; 1 only with k-omega SST) realizable-k-epsilon (1 by default; 0: k-omega SST) cells (across the tank); water at 120 rpm by default, laminar below a Reynolds number N D²/viscosity of 300. The power of a section is not that of a whole impeller: say so. whole (1: the whole tank in 3D, some minutes) and with it liquid-height clearance (turbine over the bottom) disc-diameter disc-thickness blade-height blade-length (m), of the usual proportions of a Rushton turbine unless given; cells is then 40 by default
  impeller: inlet-diameter outlet-diameter (of the circle the blades start at and of the wheel, m) inlet-height outlet-height (between its discs, m) blades (2 to 100) inlet-angle outlet-angle (of the blade with the circle it crosses, degrees: under 90 it leans back, over 90 forward) blade-thickness rpm (negative turns to the right) flow (m³/s) inlet-pressure (Pa, its total over the pressure of the exit: the flow then follows from it, and flow is only what is expected) viscosity density (kg/m³) y-plus (30) realizable-k-epsilon (1; k-omega SST by default) cells (across the wheel) whole (1: in 3D, some minutes; otherwise a section one cell high, seconds) casing (1: a spiral casing that fits the flow) and after it casing-start casing-end (radii) casing-height duct-length (m). A pump wheel in water by default. The efficiency is hydraulic: it leaves out leaks and the friction outside the discs, say so
  mixing-elbow, inside: viscosity prandtl rho-cp cell (0: automatic) y-plus layers realizable-k-epsilon (1: that turbulence model with wall functions and y-plus 40, what Fluent's tutorial uses; 0: k-omega SST), and of each piece PIECE.speed PIECE.temperature PIECE.intensity (inlets; intensity 0.05 is 5 %), PIECE.temperature or PIECE.heat-flux (walls), PIECE.levels (times its cells are halved); the pieces of mixing-elbow are cold-inlet hot-inlet outlet symmetry wall wall-side, and it also takes the sizes diameter side-diameter bend inlet-length outlet-length side-offset side-start
  cavity: side depth lid-speed viscosity cells
  enclosure: width height depth cells-x cells-y (even) grading hot-temperature cold-temperature (K) viscosity prandtl expansion gravity
  plate, plate-turbulent: length upstream height depth grading speed viscosity intensity length-scale cells-x cells-up cells-y
  airfoil: naca (2412) alpha chord speed reynolds far (20 chords, which is enough; past 50 the drag comes out some 2 % higher) wake yplus (1, or 30 with cells-normal 64: quicker, but some 7 % more drag and no use near the stall) intensity model (0 Spalart-Allmaras, 1 k-omega SST) cells-chord cells-normal cells-wake; "profile": "rae2822" or the whole path of a .dat file of coordinates instead of naca
  airfoil-compressible: mach alpha chord temperature (K) reynolds (which sets the pressure) or pressure (Pa) model (0 Spalart-Allmaras, 1 k-omega SST, 2 no viscosity) intensity viscosity-ratio viscosity (Pa s, constant; without it air's follows the temperature) iterations naca far wake yplus cells-chord cells-normal cells-wake, and "profile" as above; the RAE 2822 at Mach 0.73 and 2.79 degrees by default. Lift moves by about 2 % with the mesh: say so
  nozzle, nozzle-axisymmetric: inlet-diameter throat-diameter outlet-diameter converging-length diverging-length inlet-speed inlet-temperature outlet-pressure converging-segments diverging-segments cells-per-segment radial-cells radial-grading wedge-angle half cell-size thickness
  jet: orifice-radius length radius total-pressure total-temperature ambient-pressure axial-cells orifice-cells outer-cells radial-grading wedge-angle
  region, around: cell-size far-cell-size thickness speed viscosity intensity layers first-layer layer-growth; around also upstream downstream lateral; region also parabolic-inlet (1), and for a flow that changes with time duration (s) courant reference-length
  region with physics convection (a closed drawing, no inlet or outlet: name the hot edges hot and the cold ones cold, the rest let no heat through): cell-size thickness layers first-layer layer-growth hot-temperature cold-temperature viscosity prandtl expansion gravity
  region with an axis: cell-size wedge-angle total-pressure total-temperature back-pressure back-temperature mol-weight cp iterations
  body: speed reynolds length upstream downstream lateral wake intensity layers layer-growth yplus cells levels wake-levels model by-part conductivity heat ambient prandtl rho-cp
Viscosity is kinematic (m²/s: air 1.5e-5, water 1e-6). Laminar only holds at low Reynolds numbers: use physics rans above a few thousand. Start with a coarse mesh to see that the case is right, then refine and compare.
After create_flow_case, run_case starts it and case_results waits for the end; when a long run is still going it says so, and you call it again. If it did not converge, read system/controlDict and system/fvSolution with read_case, change one thing with edit_case and run it again. Incompressible cases give the pressure divided by the density."#;

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object", "properties": properties, "required": required,
        "additionalProperties": false,
    })
}

fn tool(name: &str, description: &str, schema: Value) -> ToolSpec {
    ToolSpec {
        name: name.to_owned(),
        description: description.to_owned(),
        schema,
        read_only: false,
        visual: false,
    }
}

fn reads(spec: ToolSpec) -> ToolSpec {
    ToolSpec {
        read_only: true,
        ..spec
    }
}

/// Exactly `n` numbers.
fn numbers(n: usize, what: &str) -> Value {
    json!({"type": "array", "items": {"type": "number"}, "minItems": n, "maxItems": n,
           "description": what})
}

fn number(what: &str) -> Value {
    json!({"type": "number", "description": what})
}

fn words(what: &str) -> Value {
    json!({"type": "string", "description": what})
}

fn one_of(words: &[&str]) -> Value {
    json!({"type": "string", "enum": words})
}

/// The outline and the holes that a plate, a piece and a flow region share.
fn with_outline(mut properties: Value) -> Value {
    let vertex = json!({"anyOf": [
        numbers(2, "x and y"),
        object(json!({
            "at": numbers(2, "x and y"),
            "name": words("the name of the edge that leaves this vertex"),
            "centre": numbers(2, "makes that edge an arc about this point"),
            "clockwise": {"type": "boolean"},
        }), &["at"]),
    ]});
    let ring = json!({"type": "array", "items": vertex.clone(), "minItems": 2});
    let outline = json!({"type": "array", "items": vertex, "minItems": 2,
        "description": "the vertices in order, in mm; it closes by itself"});
    let holes = json!({"type": "array", "items": object(json!({
        "centre": numbers(2, "of a round hole"),
        "radius": number("of a round hole"),
        "outline": ring,
        "name": words("the name of its edge"),
    }), &[])});
    if let Some(map) = properties.as_object_mut() {
        map.insert("outline".to_owned(), outline);
        map.insert("holes".to_owned(), holes);
    }
    properties
}

fn condition(what: &str) -> Value {
    json!({
        "type": "object", "description": what,
        "additionalProperties": {"type": "object", "properties": {"kind": {"type": "string"}},
                                 "required": ["kind"]},
    })
}

fn material(what: &str) -> Value {
    json!({"anyOf": [{"type": "string"}, {"type": "object"}], "description": what})
}

const ELASTIC: &str = "Steel, Aluminium, Titanium, Concrete or Wood; or an object with young_gpa, \
    poisson, density (kg/m³) and yield_mpa";

fn plate() -> ToolSpec {
    let hole = object(
        json!({
            "shape": one_of(&["round", "square"]),
            "centre_mm": numbers(2, "from the bottom left corner; the middle when left out"),
            "size_mm": number("across"),
        }),
        &["size_mm"],
    );
    let transient = object(
        json!({"initial": number("the temperature it starts at, °C"),
               "duration_s": number("how long"), "steps": number("how many time steps")}),
        &["initial", "duration_s"],
    );
    tool(
        "study_plate",
        "Sets up and solves heat conduction or plane stress in a plate, and shows it. Replaces \
         the study on screen. Then call study_results.",
        object(
            with_outline(json!({
                "kind": one_of(&["heat", "stress"]),
                "width_mm": number("of a rectangle"),
                "height_mm": number("of a rectangle"),
                "thickness_mm": number("of the plate"),
                "hole": hole,
                "material": material("for heat: Copper, Aluminium, Steel, Concrete, Glass or Wood, \
                    or an object with conductivity (W/m·K), density (kg/m³) and specific_heat \
                    (J/kg·K). For stress: Steel, Aluminium, Titanium, Concrete or Wood; or an \
                    object with young_gpa, poisson, density (kg/m³) and yield_mpa"),
                "conditions": condition("by the name of the line. Heat: {kind: insulated}, \
                    {kind: temperature, value °C}, {kind: flux, value W/m² into the plate}, \
                    {kind: convection, h W/m²K, ambient °C}, {kind: power, watts in all}. Stress: \
                    {kind: free}, {kind: fixed}, {kind: support, ux and/or uy held at that \
                    displacement in m, 0 for a slide}, {kind: force, fx, fy: newtons in all}, \
                    {kind: traction, tx, ty Pa}, {kind: pressure, value Pa, pushing on it}"),
                "source_w_m3": number("heat generated inside"),
                "transient": transient,
                "gravity": {"type": "boolean", "description": "its own weight, downwards"},
                "plane_strain": {"type": "boolean", "description": "for a long body"},
                "fineness": one_of(&["coarse", "medium", "fine"]),
            })),
            &["kind", "thickness_mm", "material", "conditions"],
        ),
    )
}

fn solid() -> ToolSpec {
    tool(
        "study_solid",
        "Sets up and solves the stress in a solid: a block, or an outline given a depth along z. \
         Replaces the study on screen. Then call study_results.",
        object(
            with_outline(json!({
                "size_mm": numbers(3, "of a block, along x, y and z"),
                "depth_mm": number("of an outline, along z"),
                "material": material(ELASTIC),
                "conditions": condition("by the name of the face: -x, +x, -y, +y, -z, +z of a \
                    block; the edge names, @bottom and @top of an outline. {kind: free}, {kind: \
                    fixed}, {kind: roller}, {kind: force, value [x, y, z] newtons in all}, {kind: \
                    traction, value [x, y, z] Pa}, {kind: pressure, value Pa}"),
                "gravity": {"type": "boolean", "description": "its own weight, along -z"},
                "quadratic": {"type": "boolean",
                    "description": "second-order elements, true unless said: bending needs them"},
                "fineness": one_of(&["coarse", "medium", "fine"]),
            })),
            &["material", "conditions"],
        ),
    )
}

fn flow_case() -> ToolSpec {
    let mut settings = Map::new();
    settings.insert("type".to_owned(), json!("object"));
    settings.insert("additionalProperties".to_owned(), json!({"type": "number"}));
    settings.insert(
        "description".to_owned(),
        json!("the settings of its kind by name; the ones left out keep a sensible value"),
    );
    tool(
        "create_flow_case",
        "Makes, meshes and opens a new flow case in the person's Vortia folder. It does not run \
         it: run_case does.",
        object(
            with_outline(json!({
                "kind": one_of(&["channel", "heated-pipe", "heated-channel", "tube-bank", "tube-bank-inline", "stirred-tank", "impeller", "mixing-elbow", "cavity", "enclosure", "plate", "plate-turbulent", "airfoil", "airfoil-compressible",
                    "nozzle", "nozzle-axisymmetric", "jet", "region", "around", "body", "inside"]),
                "name": words("a short name for its folder"),
                "settings": settings,
                "physics": one_of(&["laminar", "potential", "rans", "convection"]),
                "file": words("the whole path of a DXF (region, around) or of a STEP, STL, OBJ, \
                    PLY or glTF file (body, inside) the person gave"),
                "profile": words("airfoil, airfoil-compressible: rae2822, or the whole path of a .dat file"),
                "scale": number("multiplies the sizes of the file, such as 0.001 for one in mm"),
                "solid": words("body: a material to solve the heat inside it too"),
                "repair": {"type": "boolean", "description": "body, inside: mend holes in its surface"},
                "passage": {"type": "integer", "description": "inside: the file is the solid part; take the space inside it, 1 the most voluminous passage"},
                "pieces": {"type": "object",
                    "additionalProperties": one_of(&["inlet", "outlet", "symmetry", "wall"]),
                    "description": "inside: what each piece of the surface is, by its name"},
            })),
            &["kind", "name"],
        ),
    )
}

fn case_results() -> ToolSpec {
    let point = |what| numbers(3, what);
    tool(
        "case_results",
        "Waits for the run to end, or a minute and a half, and reads the case: how it converged, averages and extremes of \
         each field per patch, mass balance, flow, pressure and temperature at each inlet and outlet, lift and drag of an airfoil; and the walls, forces, \
         points or line asked for.",
        object(
            json!({
                "wait": {"type": "boolean",
                    "description": "false tells how the run goes without waiting for its end"},
                "time": words("one of the times written; the last when left out"),
                "fields": {"type": "array", "items": {"type": "string"}},
                "walls": {"type": "array", "items": {"type": "string"},
                    "description": "wall patches to read y+, shear, forces and heat of"},
                "forces": object(json!({
                    "patches": {"type": "array", "items": {"type": "string"}},
                    "density": number("kg/m³, to turn the forces into newtons"),
                    "speed": number("for the coefficients, m/s"),
                    "area": number("for the coefficients, m²"),
                    "length": number("for the moment coefficient, m"),
                    "centre": point("of the moment"),
                    "drag": point("its direction"),
                    "lift": point("its direction"),
                }), &["patches"]),
                "probes": {"type": "array", "maxItems": 60, "items": object(json!({
                    "field": words("its name"), "at": point("in m"),
                }), &["field", "at"])},
                "line": object(json!({
                    "field": words("its name"), "from": point("in m"), "to": point("in m"),
                    "points": number("how many, 21 when left out"),
                }), &["field", "from", "to"]),
            }),
            &[],
        ),
    )
}

pub(super) fn tools() -> Vec<ToolSpec> {
    vec![
        reads(tool(
            "list_calculators",
            "The engineering calculators and what each one asks for: flow, pipes, heat, gases, \
             nozzles, boundary layers and more.",
            object(json!({"search": words("words to narrow the list")}), &[]),
        )),
        reads(tool(
            "calculate",
            "Runs one of the calculators.",
            object(
                json!({"id": words("from list_calculators"),
                       "inputs": {"type": "object", "additionalProperties": {"type": "number"},
                                  "description": "by name; the ones left out keep their default"}}),
                &["id"],
            ),
        )),
        tool(
            "build_structure",
            "Puts a beam, truss or frame on the Structures page, solves it and gives its \
             reactions, forces, deflections and use of each member. Replaces the one on screen; \
             send the whole model each time.",
            object(
                json!({"model": words("the text of the model, in the format of the guide")}),
                &["model"],
            ),
        ),
        reads(tool(
            "analyse_structure",
            "Analyses the structure on screen further: second order (P-Delta), vibration modes, \
             buckling load factors or the response to an Eurocode 8 spectrum.",
            object(
                json!({
                    "analysis": one_of(&["static", "second_order", "modes", "buckling", "seismic"]),
                    "ground": one_of(&["A", "B", "C", "D", "E"]),
                    "spectrum": {"type": "integer", "enum": [1, 2]},
                    "acceleration_g": number("of the ground, in g"),
                    "damping": number("a ratio such as 0.05"),
                    "behaviour": number("the behaviour factor q"),
                    "axis": one_of(&["x", "y", "z"]),
                }),
                &["analysis"],
            ),
        )),
        plate(),
        solid(),
        reads(tool(
            "study_results",
            "Waits for the plate or the solid on screen to be solved and gives its numbers: \
             extremes and where they are, reactions or heat balance, safety factor, and the \
             values at the points asked for.",
            object(
                json!({"probes_mm": {"type": "array", "maxItems": 50,
                    "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 3},
                    "description": "points, [x, y] in a plate and [x, y, z] in a solid"}}),
                &[],
            ),
        )),
        flow_case(),
        reads(tool(
            "list_cases",
            "The flow cases that can be opened and the one that is open.",
            object(json!({}), &[]),
        )),
        tool(
            "open_case",
            "Opens a flow case of list_cases.",
            object(
                json!({"case": words("its path or its folder name")}),
                &["case"],
            ),
        ),
        reads(tool(
            "read_case",
            "Without a file: what the open case is, its mesh, fields and files. With one: its text.",
            object(
                json!({"file": words("such as system/fvSolution or 0/U")}),
                &[],
            ),
        )),
        tool(
            "edit_case",
            "Changes one place of a file of the open case. The text to find has to be in the file \
             exactly once.",
            object(
                json!({"file": words("such as system/controlDict"),
                       "find": words("the exact text to replace"), "replace": words("the new text")}),
                &["file", "find", "replace"],
            ),
        ),
        tool(
            "run_case",
            "Starts solving the open flow case. Then call case_results.",
            object(json!({}), &[]),
        ),
        tool(
            "stop_case",
            "Stops the run that is going on.",
            object(json!({}), &[]),
        ),
        reads(case_results()),
        ToolSpec {
            visual: true,
            ..reads(tool(
                "view",
                "A picture of the work on screen. It can first change what is shown: the diagram \
                 of a structure, the field of a stress study, or the tab, field, slice and place \
                 of a flow case. An airfoil or a body is a dot in the whole domain: look near it.",
                object(
                    json!({
                        "diagram": one_of(&["loads", "axial", "shear", "moment", "deflection",
                            "modes", "buckling", "seismic", "torque", "momenty"]),
                        "field": words("of a flow case, such as U, p or T; or of a stress study: \
                            Von Mises stress, Displacement, Stress σx…"),
                        "slice": object(json!({
                            "axis": one_of(&["x", "y", "z"]),
                            "at": number("where along it, from 0 to 1"),
                        }), &["axis"]),
                        "near": object(json!({
                            "at": numbers(3, "the point of the mesh to look at, in metres"),
                            "across": number("how much of what is around it to show, in metres"),
                        }), &["at", "across"]),
                        "tab": one_of(&["run", "mesh", "results"]),
                    }),
                    &[],
                ),
            ))
        },
    ]
}

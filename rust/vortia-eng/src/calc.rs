// SPDX-License-Identifier: GPL-3.0-or-later
//! The toolbox as a catalogue of calculators.
//!
//! Every tool has an id, a title, the inputs it takes (with the unit people think in and a
//! default) and a function that returns labelled results. The command line (`vortia calc`)
//! and the application's Engineering page both read this one table, so the two always offer
//! the same tools with the same numbers, and a tool added here appears in both.
//!
//! Inputs are in the units an engineer types (kilometres, degrees, bar, litres per second),
//! converted to SI on the way into the engines.

use crate::{
    Error, Result, aero, atmosphere, domain, fluids, gasdynamics as gd, mechanics as mech,
    pipeflow, propulsion, thermal,
};
use std::f64::consts::PI;

/// The family a tool belongs to (a heading in the application, a section of `vortia calc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The standard atmosphere and airspeeds.
    Atmosphere,
    /// Compressible flow: shocks, expansions, nozzles, duct flow.
    GasDynamics,
    /// Rockets and orbits.
    Propulsion,
    /// Airfoils and wings.
    Aerodynamics,
    /// Convection, fins, transient conduction, radiation.
    HeatTransfer,
    /// Pipes, networks, channels and surge.
    Pipes,
    /// Beams, buckling, stress states, sections, shafts, vessels and springs.
    Structures,
}

impl Group {
    /// The groups in the order they are listed.
    pub const ALL: [Group; 7] = [
        Group::Atmosphere,
        Group::GasDynamics,
        Group::Propulsion,
        Group::Aerodynamics,
        Group::HeatTransfer,
        Group::Pipes,
        Group::Structures,
    ];

    /// The group's name.
    pub fn title(self) -> &'static str {
        match self {
            Group::Atmosphere => "Atmosphere",
            Group::GasDynamics => "Gas dynamics",
            Group::Propulsion => "Propulsion and orbits",
            Group::Aerodynamics => "Aerodynamics",
            Group::HeatTransfer => "Heat transfer",
            Group::Pipes => "Pipes and channels",
            Group::Structures => "Structures and materials",
        }
    }
}

/// One number a tool asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Input {
    /// The name used on the command line (`mach=2`).
    pub name: &'static str,
    /// What the field is called.
    pub label: &'static str,
    /// The unit the number is typed in.
    pub unit: &'static str,
    /// What it is when left out.
    pub default: f64,
}

/// One number a tool reports.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// What it is.
    pub label: &'static str,
    /// Its value.
    pub value: f64,
    /// Its unit (empty for a ratio).
    pub unit: &'static str,
}

/// What a tool returns: the numbers, and a line of words where the answer has a name (the
/// nozzle regime, a warning that a correlation is being stretched).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    /// Labelled results.
    pub rows: Vec<Output>,
    /// Remarks.
    pub notes: Vec<&'static str>,
}

impl Report {
    fn row(mut self, label: &'static str, value: f64, unit: &'static str) -> Report {
        self.rows.push(Output { label, value, unit });
        self
    }

    fn note(mut self, text: &'static str) -> Report {
        self.notes.push(text);
        self
    }
}

/// The values a tool runs with, by input name.
pub struct Values<'a> {
    inputs: &'static [Input],
    given: &'a [(String, f64)],
}

impl Values<'_> {
    /// The value of input `name`: what was given, or its default.
    pub fn get(&self, name: &str) -> f64 {
        self.given
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| *v)
            .or_else(|| {
                self.inputs
                    .iter()
                    .find(|i| i.name == name)
                    .map(|i| i.default)
            })
            .unwrap_or(f64::NAN)
    }
}

/// A calculator.
#[derive(Clone, Copy)]
pub struct Tool {
    /// Its id (`normal-shock`).
    pub id: &'static str,
    /// Its family.
    pub group: Group,
    /// Its name.
    pub title: &'static str,
    /// One sentence on what it computes and from what.
    pub summary: &'static str,
    /// What it asks for.
    pub inputs: &'static [Input],
    run: fn(&Values) -> Result<Report>,
}

impl Tool {
    /// Runs the tool. Inputs not given take their defaults; a name the tool does not have, or a
    /// value that is not a finite number, is an error.
    pub fn run(&self, given: &[(String, f64)]) -> Result<Report> {
        for (name, value) in given {
            if !self.inputs.iter().any(|i| i.name == name) {
                let names: Vec<_> = self.inputs.iter().map(|i| i.name).collect();
                return domain(format!(
                    "{} has no input '{name}' (it takes {})",
                    self.id,
                    names.join(", ")
                ));
            }
            if !value.is_finite() {
                return domain(format!("{name} must be a finite number, got {value}"));
            }
        }
        (self.run)(&Values {
            inputs: self.inputs,
            given,
        })
    }
}

/// Every tool.
pub fn tools() -> &'static [Tool] {
    TOOLS
}

/// The tool at this position of the catalogue, or the first when the position is past the end.
pub fn tool_or_first(index: usize) -> &'static Tool {
    TOOLS
        .get(index)
        .or_else(|| TOOLS.first())
        .unwrap_or(&NO_TOOL)
}

/// Stands in only if the catalogue were empty, which a test rules out.
static NO_TOOL: Tool = Tool {
    id: "none",
    group: Group::Atmosphere,
    title: "No tool",
    summary: "",
    inputs: &[],
    run: |_| Ok(Report::default()),
};

/// The tool with this id.
pub fn find(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}

const fn input(name: &'static str, label: &'static str, unit: &'static str, default: f64) -> Input {
    Input {
        name,
        label,
        unit,
        default,
    }
}

const EARTH_MU: f64 = 3.986_004_418e14;
const EARTH_RADIUS: f64 = 6_378_137.0;
const GAMMA: Input = input("gamma", "Ratio of specific heats", "", 1.4);

fn deg(v: f64) -> f64 {
    v.to_radians()
}

static TOOLS: &[Tool] = &[
    Tool {
        id: "isa",
        group: Group::Atmosphere,
        title: "Standard atmosphere",
        summary: "The 1976 International Standard Atmosphere at a geopotential altitude, with an optional temperature offset.",
        inputs: &[
            input("altitude", "Altitude", "m", 11_000.0),
            input("dt", "Temperature offset from ISA", "K", 0.0),
        ],
        run: |v| {
            let a = atmosphere::isa(v.get("altitude"), v.get("dt"))?;
            Ok(Report::default()
                .row("Temperature", a.temperature, "K")
                .row("Pressure", a.pressure, "Pa")
                .row("Density", a.density, "kg/m³")
                .row("Speed of sound", a.speed_of_sound, "m/s")
                .row("Dynamic viscosity", a.viscosity, "Pa s")
                .row("Kinematic viscosity", a.kinematic_viscosity, "m²/s")
                .row("Density ratio σ", a.sigma(), ""))
        },
    },
    Tool {
        id: "airspeeds",
        group: Group::Atmosphere,
        title: "True, calibrated and equivalent airspeed",
        summary: "What the indicator reads, the true speed and the Mach number for one flight condition.",
        inputs: &[
            input("altitude", "Altitude", "m", 11_000.0),
            input("mach", "Mach number", "", 0.8),
            input("dt", "Temperature offset from ISA", "K", 0.0),
        ],
        run: |v| {
            let air = atmosphere::isa(v.get("altitude"), v.get("dt"))?;
            let s = atmosphere::airspeeds_from_mach(&air, v.get("mach"))?;
            Ok(Report::default()
                .row("True airspeed", s.tas, "m/s")
                .row("Calibrated airspeed", s.cas, "m/s")
                .row("Equivalent airspeed", s.eas, "m/s")
                .row("Dynamic pressure", s.dynamic_pressure, "Pa")
                .row("Impact pressure", s.impact_pressure, "Pa"))
        },
    },
    Tool {
        id: "isentropic",
        group: Group::GasDynamics,
        title: "Isentropic flow",
        summary: "Total-to-static ratios and the area ratio at a Mach number.",
        inputs: &[input("mach", "Mach number", "", 2.0), GAMMA],
        run: |v| {
            let s = gd::isentropic(v.get("mach"), v.get("gamma"))?;
            Ok(Report::default()
                .row("T0 / T", s.t0_t, "")
                .row("p0 / p", s.p0_p, "")
                .row("ρ0 / ρ", s.rho0_rho, "")
                .row("A / A*", s.a_astar, ""))
        },
    },
    Tool {
        id: "normal-shock",
        group: Group::GasDynamics,
        title: "Normal shock",
        summary: "The jump in Mach number, pressure, density, temperature and total pressure across a normal shock.",
        inputs: &[input("mach", "Upstream Mach number", "", 2.0), GAMMA],
        run: |v| {
            let s = gd::normal_shock(v.get("mach"), v.get("gamma"))?;
            Ok(Report::default()
                .row("Downstream Mach", s.m2, "")
                .row("p2 / p1", s.p2_p1, "")
                .row("ρ2 / ρ1", s.rho2_rho1, "")
                .row("T2 / T1", s.t2_t1, "")
                .row("p02 / p01", s.p02_p01, ""))
        },
    },
    Tool {
        id: "oblique-shock",
        group: Group::GasDynamics,
        title: "Oblique shock",
        summary: "The weak (or strong) shock a wedge makes in a supersonic stream, from the θ–β–M relation.",
        inputs: &[
            input("mach", "Upstream Mach number", "", 2.0),
            input("theta", "Flow deflection", "deg", 10.0),
            input("strong", "Strong solution (1) or weak (0)", "", 0.0),
            GAMMA,
        ],
        run: |v| {
            let strength = if v.get("strong") >= 0.5 {
                gd::Strength::Strong
            } else {
                gd::Strength::Weak
            };
            let m = v.get("mach");
            let g = v.get("gamma");
            let s = gd::oblique_shock(m, deg(v.get("theta")), g, strength)?;
            let (theta_max, _) = gd::max_deflection(m, g)?;
            Ok(Report::default()
                .row("Wave angle β", s.beta.to_degrees(), "deg")
                .row("Downstream Mach", s.m2, "")
                .row("p2 / p1", s.p2_p1, "")
                .row("ρ2 / ρ1", s.rho2_rho1, "")
                .row("T2 / T1", s.t2_t1, "")
                .row("p02 / p01", s.p02_p01, "")
                .row("Largest attached deflection", theta_max.to_degrees(), "deg"))
        },
    },
    Tool {
        id: "expansion",
        group: Group::GasDynamics,
        title: "Prandtl–Meyer expansion",
        summary: "Flow turning round a convex corner through an expansion fan.",
        inputs: &[
            input("mach", "Upstream Mach number", "", 2.0),
            input("theta", "Turning angle", "deg", 10.0),
            GAMMA,
        ],
        run: |v| {
            let e = gd::expansion(v.get("mach"), deg(v.get("theta")), v.get("gamma"))?;
            Ok(Report::default()
                .row("Downstream Mach", e.m2, "")
                .row("p2 / p1", e.p2_p1, "")
                .row("T2 / T1", e.t2_t1, "")
                .row("ρ2 / ρ1", e.rho2_rho1, "")
                .row("Leading Mach angle", e.mu1.to_degrees(), "deg")
                .row("Trailing Mach angle", e.mu2.to_degrees(), "deg"))
        },
    },
    Tool {
        id: "cone",
        group: Group::GasDynamics,
        title: "Supersonic flow over a cone",
        summary: "The Taylor–Maccoll solution: shock angle and surface state of a cone in a supersonic stream.",
        inputs: &[
            input("mach", "Free-stream Mach number", "", 5.0),
            input("cone", "Cone half-angle", "deg", 15.0),
            GAMMA,
        ],
        run: |v| {
            let c = gd::cone_flow(v.get("mach"), deg(v.get("cone")), v.get("gamma"))?;
            Ok(Report::default()
                .row("Shock angle", c.beta.to_degrees(), "deg")
                .row("Surface Mach", c.m_surface, "")
                .row("Surface p / p∞", c.p_surface_p1, "")
                .row("Surface T / T∞", c.t_surface_t1, ""))
        },
    },
    Tool {
        id: "nozzle",
        group: Group::GasDynamics,
        title: "Converging–diverging nozzle",
        summary: "Regime, mass flow and thrust of a nozzle fed from a reservoir, at a given back pressure.",
        inputs: &[
            input("p0", "Reservoir pressure", "bar", 10.0),
            input("t0", "Reservoir temperature", "K", 600.0),
            input("throat", "Throat area", "cm²", 10.0),
            input("exit", "Exit area", "cm²", 30.0),
            input("back", "Back (ambient) pressure", "bar", 1.01325),
            GAMMA,
            input("r", "Gas constant", "J/(kg K)", 287.0),
        ],
        run: |v| {
            let n = gd::Nozzle {
                p0: v.get("p0") * 1.0e5,
                t0: v.get("t0"),
                a_throat: v.get("throat") * 1.0e-4,
                a_exit: v.get("exit") * 1.0e-4,
                gamma: v.get("gamma"),
                r: v.get("r"),
            };
            let f = n.flow(v.get("back") * 1.0e5)?;
            let (regime, shock) = match f.regime {
                gd::NozzleRegime::NoFlow => ("Regime: no flow.", None),
                gd::NozzleRegime::Subsonic => (
                    "Regime: subsonic throughout, the throat is not choked.",
                    None,
                ),
                gd::NozzleRegime::ShockInside {
                    m_before,
                    shock_a_astar,
                } => (
                    "Regime: choked, with a normal shock in the diverging part.",
                    Some((m_before, shock_a_astar)),
                ),
                gd::NozzleRegime::ShockAtExit => {
                    ("Regime: choked, the shock is at the exit plane.", None)
                }
                gd::NozzleRegime::OverExpanded => (
                    "Regime: over-expanded, with oblique shocks outside the exit.",
                    None,
                ),
                gd::NozzleRegime::Design => {
                    ("Regime: perfectly expanded (the design point).", None)
                }
                gd::NozzleRegime::UnderExpanded => (
                    "Regime: under-expanded, with expansion fans outside the exit.",
                    None,
                ),
            };
            let mut r = Report::default()
                .row("Mass flow", f.mass_flow, "kg/s")
                .row("Exit Mach", f.m_exit, "")
                .row("Exit pressure", f.p_exit / 1.0e5, "bar")
                .row("Exit temperature", f.t_exit, "K")
                .row("Exit velocity", f.v_exit, "m/s")
                .row("Thrust", f.thrust, "N")
                .row("Thrust coefficient", f.thrust_coefficient, "")
                .row(
                    "First critical back pressure",
                    f.p_back_first_critical / 1.0e5,
                    "bar",
                )
                .row(
                    "Second critical back pressure",
                    f.p_back_second_critical / 1.0e5,
                    "bar",
                )
                .row("Design back pressure", f.p_back_design / 1.0e5, "bar")
                .note(regime);
            if let Some((m_before, a_astar)) = shock {
                r = r.row("Mach before the shock", m_before, "").row(
                    "Shock position A / A*",
                    a_astar,
                    "",
                );
            }
            if f.separation_likely {
                r = r.note("The exit pressure is below 0.4 of ambient (Summerfield): the flow is likely to separate inside the nozzle.");
            }
            Ok(r)
        },
    },
    Tool {
        id: "fanno",
        group: Group::GasDynamics,
        title: "Adiabatic duct with friction (Fanno)",
        summary: "A duct of friction parameter 4fL/D: the exit Mach number, and whether the duct chokes.",
        inputs: &[
            input("mach", "Inlet Mach number", "", 2.0),
            input("fl", "Friction parameter 4 f L / D", "", 0.3),
            GAMMA,
        ],
        run: |v| {
            let d = gd::fanno_duct(v.get("mach"), v.get("fl"), v.get("gamma"))?;
            Ok(Report::default()
                .row("Exit Mach", d.m2, "")
                .row("p2 / p1", d.p2_p1, "")
                .row("T2 / T1", d.t2_t1, "")
                .row("p02 / p01", d.p02_p01, ""))
        },
    },
    Tool {
        id: "rayleigh",
        group: Group::GasDynamics,
        title: "Duct with heat addition (Rayleigh)",
        summary: "Frictionless duct heated until its total temperature rises by a ratio: the exit Mach number.",
        inputs: &[
            input("mach", "Inlet Mach number", "", 0.4),
            input("t0ratio", "Total temperature ratio T02/T01", "", 1.5),
            GAMMA,
        ],
        run: |v| {
            let d = gd::rayleigh_duct(v.get("mach"), v.get("t0ratio"), v.get("gamma"))?;
            Ok(Report::default()
                .row("Exit Mach", d.m2, "")
                .row("p2 / p1", d.p2_p1, "")
                .row("T2 / T1", d.t2_t1, "")
                .row("p02 / p01", d.p02_p01, ""))
        },
    },
    Tool {
        id: "rocket",
        group: Group::Propulsion,
        title: "Rocket equation",
        summary: "Velocity change of a stage from its specific impulse and mass ratio.",
        inputs: &[
            input("isp", "Specific impulse", "s", 350.0),
            input("m0", "Initial mass", "kg", 10_000.0),
            input("mf", "Final mass", "kg", 3_000.0),
        ],
        run: |v| {
            let dv = propulsion::delta_v(v.get("isp"), v.get("m0"), v.get("mf"))?;
            Ok(Report::default()
                .row("Δv", dv, "m/s")
                .row("Mass ratio", v.get("m0") / v.get("mf"), "")
                .row("Propellant", v.get("m0") - v.get("mf"), "kg")
                .row("Exhaust velocity", v.get("isp") * fluids::G0, "m/s"))
        },
    },
    Tool {
        id: "hohmann",
        group: Group::Propulsion,
        title: "Hohmann transfer around Earth",
        summary: "Two burns between circular, coplanar orbits at given altitudes.",
        inputs: &[
            input("from", "Initial altitude", "km", 300.0),
            input("to", "Final altitude", "km", 35_786.0),
        ],
        run: |v| {
            let r1 = EARTH_RADIUS + v.get("from") * 1.0e3;
            let r2 = EARTH_RADIUS + v.get("to") * 1.0e3;
            let h = propulsion::hohmann(EARTH_MU, r1, r2)?;
            Ok(Report::default()
                .row("First burn", h.dv1, "m/s")
                .row("Second burn", h.dv2, "m/s")
                .row("Total Δv", h.dv_total, "m/s")
                .row("Transfer time", h.transfer_time / 3600.0, "h")
                .row(
                    "Initial orbital speed",
                    propulsion::circular_velocity(EARTH_MU, r1)?,
                    "m/s",
                ))
        },
    },
    Tool {
        id: "thin-airfoil",
        group: Group::Aerodynamics,
        title: "Thin airfoil (NACA four-digit camber)",
        summary: "Lift and moment of a cambered thin airfoil, from thin-airfoil theory.",
        inputs: &[
            input("camber", "Maximum camber", "% chord", 2.0),
            input("position", "Position of maximum camber", "% chord", 40.0),
            input("alpha", "Angle of attack", "deg", 4.0),
        ],
        run: |v| {
            let a = aero::naca4_thin(v.get("camber") / 100.0, v.get("position") / 100.0)?;
            let alpha = deg(v.get("alpha"));
            Ok(Report::default()
                .row("Zero-lift angle", a.alpha_l0.to_degrees(), "deg")
                .row("Lift coefficient", a.cl(alpha), "")
                .row("Moment about quarter chord", a.cm_c4, ""))
        },
    },
    Tool {
        id: "wing",
        group: Group::Aerodynamics,
        title: "Finite wing (lifting line)",
        summary: "Glauert lifting-line solution for a tapered wing: lift, induced drag and span efficiency.",
        inputs: &[
            input("span", "Span", "m", 10.0),
            input("root", "Root chord", "m", 1.4),
            input("tip", "Tip chord", "m", 0.7),
            input("alpha", "Angle of attack", "deg", 4.0),
        ],
        run: |v| {
            let wing = aero::Wing::flat(
                v.get("span"),
                aero::Planform::Tapered {
                    root_chord: v.get("root"),
                    tip_chord: v.get("tip"),
                },
            );
            let l = aero::lifting_line(&wing, deg(v.get("alpha")), 40)?;
            Ok(Report::default()
                .row("Wing area", wing.area(), "m²")
                .row("Aspect ratio", l.aspect_ratio, "")
                .row("Lift coefficient", l.cl, "")
                .row("Induced drag coefficient", l.cdi, "")
                .row("Span efficiency e", l.e, "")
                .row(
                    "Lift-curve slope",
                    aero::wing_lift_slope(&wing, 40)? * PI / 180.0,
                    "per deg",
                ))
        },
    },
    Tool {
        id: "flat-plate",
        group: Group::HeatTransfer,
        title: "Forced convection over a flat plate (air)",
        summary: "Average heat transfer coefficient of an isothermal plate in an air stream.",
        inputs: &[
            input("speed", "Air speed", "m/s", 10.0),
            input("length", "Plate length", "m", 0.5),
            input("film", "Film temperature", "K", 320.0),
            input("pressure", "Pressure", "kPa", 101.325),
        ],
        run: |v| {
            let air = fluids::air(v.get("film"), v.get("pressure") * 1.0e3)?;
            let re = air.reynolds(v.get("speed"), v.get("length"));
            let c = thermal::flat_plate(re, air.prandtl(), air.conductivity, v.get("length"))?;
            let mut r = Report::default()
                .row("Reynolds number", re, "")
                .row("Prandtl number", air.prandtl(), "")
                .row("Nusselt number", c.nu, "")
                .row("Heat transfer coefficient", c.h, "W/(m² K)");
            if re >= thermal::RE_CRITICAL_PLATE {
                r = r.note("The boundary layer turns turbulent part-way along the plate; the mixed correlation is used.");
            }
            Ok(r)
        },
    },
    Tool {
        id: "cylinder",
        group: Group::HeatTransfer,
        title: "Cross-flow over a cylinder (air)",
        summary: "Churchill–Bernstein average heat transfer coefficient of a cylinder in an air stream.",
        inputs: &[
            input("speed", "Air speed", "m/s", 5.0),
            input("diameter", "Diameter", "mm", 50.0),
            input("film", "Film temperature", "K", 320.0),
        ],
        run: |v| {
            let air = fluids::air(v.get("film"), 101_325.0)?;
            let d = v.get("diameter") * 1.0e-3;
            let re = air.reynolds(v.get("speed"), d);
            let c = thermal::cylinder_cross_flow(re, air.prandtl(), air.conductivity, d)?;
            Ok(Report::default()
                .row("Reynolds number", re, "")
                .row("Nusselt number", c.nu, "")
                .row("Heat transfer coefficient", c.h, "W/(m² K)"))
        },
    },
    Tool {
        id: "pipe-heat",
        group: Group::HeatTransfer,
        title: "Turbulent pipe flow of water (Gnielinski)",
        summary: "Nusselt number and heat transfer coefficient inside a pipe carrying water.",
        inputs: &[
            input("flow", "Volume flow", "L/s", 1.0),
            input("diameter", "Inside diameter", "mm", 40.0),
            input("temperature", "Water temperature", "°C", 40.0),
        ],
        run: |v| {
            let w = fluids::water(v.get("temperature") + 273.15)?;
            let d = v.get("diameter") * 1.0e-3;
            let speed = v.get("flow") * 1.0e-3 / (PI * d * d / 4.0);
            let re = w.reynolds(speed, d);
            let c = thermal::gnielinski(re, w.prandtl(), w.conductivity, d)?;
            Ok(Report::default()
                .row("Velocity", speed, "m/s")
                .row("Reynolds number", re, "")
                .row("Prandtl number", w.prandtl(), "")
                .row("Nusselt number", c.nu, "")
                .row("Heat transfer coefficient", c.h, "W/(m² K)"))
        },
    },
    Tool {
        id: "pin-fin",
        group: Group::HeatTransfer,
        title: "Pin fin",
        summary: "Heat lost, efficiency and effectiveness of a cylindrical fin with an insulated tip.",
        inputs: &[
            input("k", "Conductivity", "W/(m K)", 240.0),
            input("h", "Convection coefficient", "W/(m² K)", 100.0),
            input("diameter", "Diameter", "mm", 5.0),
            input("length", "Length", "mm", 50.0),
            input("excess", "Base temperature above the fluid", "K", 100.0),
        ],
        run: |v| {
            let d = v.get("diameter") * 1.0e-3;
            let fin = thermal::Fin {
                k: v.get("k"),
                h: v.get("h"),
                area: PI * d * d / 4.0,
                perimeter: PI * d,
                length: v.get("length") * 1.0e-3,
            };
            let f = fin.analyse(v.get("excess"), thermal::Tip::Adiabatic)?;
            Ok(Report::default()
                .row("Fin parameter m", f.m, "1/m")
                .row("Heat lost", f.heat, "W")
                .row("Efficiency", f.efficiency, "")
                .row("Effectiveness", f.effectiveness, "")
                .row("Tip temperature excess ratio", f.tip_ratio, ""))
        },
    },
    Tool {
        id: "pipe-loss",
        group: Group::Pipes,
        title: "Pressure drop in a water pipe",
        summary: "Darcy–Weisbach friction (Colebrook) and fitting losses of water in a straight pipe.",
        inputs: &[
            input("flow", "Volume flow", "L/s", 10.0),
            input("diameter", "Inside diameter", "mm", 100.0),
            input("length", "Length", "m", 100.0),
            input("roughness", "Absolute roughness", "mm", 0.045),
            input("k", "Sum of fitting loss coefficients", "", 0.0),
            input("temperature", "Water temperature", "°C", 20.0),
        ],
        run: |v| {
            let w = fluids::water(v.get("temperature") + 273.15)?;
            let pipe = pipeflow::Pipe {
                diameter: v.get("diameter") * 1.0e-3,
                length: v.get("length"),
                roughness: v.get("roughness") * 1.0e-3,
                k_minor: v.get("k"),
            };
            let l = pipe.loss(v.get("flow") * 1.0e-3, &w)?;
            let mut r = Report::default()
                .row("Velocity", l.velocity, "m/s")
                .row("Reynolds number", l.re, "")
                .row("Friction factor f", l.f, "")
                .row("Friction drop", l.dp_friction / 1.0e3, "kPa")
                .row("Fitting drop", l.dp_minor / 1.0e3, "kPa")
                .row("Total drop", l.dp / 1.0e3, "kPa")
                .row("Head loss", l.head, "m");
            if l.regime == pipeflow::Regime::Transitional {
                r = r.note(
                    "Re is between 2300 and 4000: the friction factor is uncertain in this range.",
                );
            }
            if l.velocity > 3.0 {
                r = r.note("The velocity is above 3 m/s, usually the limit for noise and erosion in water lines.");
            }
            Ok(r)
        },
    },
    Tool {
        id: "pipe-size",
        group: Group::Pipes,
        title: "Pipe diameter for a pressure budget",
        summary: "The smallest inside diameter that carries a flow within a pressure drop.",
        inputs: &[
            input("flow", "Volume flow", "L/s", 10.0),
            input("drop", "Allowed pressure drop", "kPa", 50.0),
            input("length", "Length", "m", 100.0),
            input("roughness", "Absolute roughness", "mm", 0.045),
            input("k", "Sum of fitting loss coefficients", "", 0.0),
            input("temperature", "Water temperature", "°C", 20.0),
        ],
        run: |v| {
            let w = fluids::water(v.get("temperature") + 273.15)?;
            let d = pipeflow::diameter_for_pressure_drop(
                v.get("flow") * 1.0e-3,
                v.get("drop") * 1.0e3,
                v.get("length"),
                v.get("roughness") * 1.0e-3,
                v.get("k"),
                &w,
            )?;
            let speed = v.get("flow") * 1.0e-3 / (PI * d * d / 4.0);
            Ok(Report::default()
                .row("Inside diameter", d * 1.0e3, "mm")
                .row("Velocity", speed, "m/s"))
        },
    },
    Tool {
        id: "channel",
        group: Group::Pipes,
        title: "Open channel (Manning)",
        summary: "Flow, normal and critical depth and Froude number of a trapezoidal channel.",
        inputs: &[
            input("width", "Bottom width", "m", 3.0),
            input(
                "slope_side",
                "Side slope (horizontal per vertical)",
                "",
                0.0,
            ),
            input("depth", "Flow depth", "m", 1.0),
            input("n", "Manning n", "", 0.013),
            input("bed", "Bed slope", "", 0.001),
        ],
        run: |v| {
            let s = pipeflow::Section {
                width: v.get("width"),
                side_slope: v.get("slope_side"),
            };
            let f = s.flow(v.get("depth"), v.get("n"), v.get("bed"))?;
            let yc = s.critical_depth(f.q)?;
            let mut r = Report::default()
                .row("Flow", f.q, "m³/s")
                .row("Velocity", f.velocity, "m/s")
                .row("Area", f.area, "m²")
                .row("Froude number", f.froude, "")
                .row("Critical depth", yc, "m");
            r = r.note(if f.froude < 1.0 {
                "Subcritical flow (mild slope)."
            } else {
                "Supercritical flow (steep slope)."
            });
            Ok(r)
        },
    },
    Tool {
        id: "water-hammer",
        group: Group::Pipes,
        title: "Water hammer",
        summary: "Wave speed in an elastic pipe and the Joukowsky surge pressure of a sudden stop.",
        inputs: &[
            input("diameter", "Inside diameter", "mm", 500.0),
            input("wall", "Wall thickness", "mm", 10.0),
            input("young", "Young's modulus of the wall", "GPa", 200.0),
            input("speed", "Flow velocity stopped", "m/s", 2.0),
            input("length", "Pipe length", "m", 1_000.0),
        ],
        run: |v| {
            let w = fluids::water(293.15)?;
            let a = pipeflow::wave_speed(
                2.19e9,
                w.density,
                v.get("diameter") * 1.0e-3,
                v.get("wall") * 1.0e-3,
                v.get("young") * 1.0e9,
            )?;
            let dp = pipeflow::joukowsky(w.density, a, v.get("speed"))?;
            Ok(Report::default()
                .row("Wave speed", a, "m/s")
                .row("Surge pressure", dp / 1.0e5, "bar")
                .row(
                    "Critical closure time",
                    pipeflow::critical_closure_time(v.get("length"), a)?,
                    "s",
                ))
        },
    },
    Tool {
        id: "beam-simple",
        group: Group::Structures,
        title: "Simply supported beam",
        summary: "Reactions, peak bending moment and largest deflection of a beam on two supports under a uniform load and a point load.",
        inputs: &[
            input("length", "Span", "m", 6.0),
            input("w", "Uniform load (downwards)", "kN/m", 20.0),
            input("p", "Point load (downwards)", "kN", 0.0),
            input("a", "Point load from the left support", "m", 3.0),
            input("e", "Young's modulus", "GPa", 210.0),
            input("i", "Second moment of area", "cm⁴", 8356.0),
        ],
        run: |v| {
            let ei = v.get("e") * 1e9 * v.get("i") * 1e-8;
            let b = mech::simple_beam(
                v.get("length"),
                v.get("w") * 1e3,
                v.get("p") * 1e3,
                v.get("a"),
                ei,
            )?;
            Ok(Report::default()
                .row("Left reaction", b.ra / 1e3, "kN")
                .row("Right reaction", b.rb / 1e3, "kN")
                .row("Largest bending moment", b.m_max / 1e3, "kN·m")
                .row("Moment at", b.m_at, "m")
                .row("Largest deflection", b.defl_max * 1e3, "mm")
                .row("Deflection at", b.defl_at, "m"))
        },
    },
    Tool {
        id: "beam-cantilever",
        group: Group::Structures,
        title: "Cantilever",
        summary: "Fixed-end reaction and moment and the tip deflection and slope of a cantilever under a uniform load and a tip load.",
        inputs: &[
            input("length", "Length", "m", 3.0),
            input("w", "Uniform load (downwards)", "kN/m", 4.0),
            input("p", "Tip load (downwards)", "kN", 15.0),
            input("e", "Young's modulus", "GPa", 210.0),
            input("i", "Second moment of area", "cm⁴", 3892.0),
        ],
        run: |v| {
            let ei = v.get("e") * 1e9 * v.get("i") * 1e-8;
            let c = mech::cantilever(v.get("length"), v.get("w") * 1e3, v.get("p") * 1e3, ei)?;
            Ok(Report::default()
                .row("Fixed-end reaction", c.shear / 1e3, "kN")
                .row("Fixed-end moment", c.moment / 1e3, "kN·m")
                .row("Tip deflection", c.tip_deflection * 1e3, "mm")
                .row("Tip rotation", c.tip_slope * 1e3, "mrad"))
        },
    },
    Tool {
        id: "buckling",
        group: Group::Structures,
        title: "Column buckling (Euler)",
        summary: "The critical load of a slender column from its length, end conditions and section.",
        inputs: &[
            input("length", "Length", "m", 5.0),
            input("k", "Effective-length factor", "", 1.0),
            input("e", "Young's modulus", "GPa", 210.0),
            input("i", "Second moment of area", "cm⁴", 603.8),
            input("area", "Area", "cm²", 53.8),
        ],
        run: |v| {
            let b = mech::euler_buckling(
                v.get("length"),
                v.get("k"),
                v.get("e") * 1e9,
                v.get("i") * 1e-8,
                v.get("area") * 1e-4,
            )?;
            let report = Report::default()
                .row("Critical load", b.load / 1e3, "kN")
                .row("Critical stress", b.stress / 1e6, "MPa")
                .row("Radius of gyration", b.radius * 1e3, "mm")
                .row("Slenderness", b.slenderness, "");
            Ok(if b.slenderness < 90.0 {
                report.note("Slenderness below about 90: the column yields before it buckles elastically, so Euler's load overestimates what it carries.")
            } else {
                report
            })
        },
    },
    Tool {
        id: "mohr",
        group: Group::Structures,
        title: "Plane stress and Mohr's circle",
        summary: "Principal stresses, maximum shear and the von Mises and Tresca equivalents of a plane stress state.",
        inputs: &[
            input("sx", "Normal stress σx", "MPa", 80.0),
            input("sy", "Normal stress σy", "MPa", -40.0),
            input("txy", "Shear stress τxy", "MPa", 30.0),
        ],
        run: |v| {
            let m = mech::mohr(v.get("sx") * 1e6, v.get("sy") * 1e6, v.get("txy") * 1e6)?;
            Ok(Report::default()
                .row("Principal stress σ1", m.s1 / 1e6, "MPa")
                .row("Principal stress σ2", m.s2 / 1e6, "MPa")
                .row("Maximum shear", m.tau_max / 1e6, "MPa")
                .row("Principal angle", m.theta.to_degrees(), "deg")
                .row("Von Mises stress", m.von_mises / 1e6, "MPa")
                .row("Tresca stress", m.tresca / 1e6, "MPa"))
        },
    },
    Tool {
        id: "section-rect",
        group: Group::Structures,
        title: "Rectangular section",
        summary: "Area, second moments, section moduli and radius of gyration of a solid rectangle.",
        inputs: &[
            input("b", "Width", "mm", 200.0),
            input("h", "Depth", "mm", 400.0),
        ],
        run: |v| {
            let s = mech::rect_section(v.get("b") * 1e-3, v.get("h") * 1e-3)?;
            Ok(Report::default()
                .row("Area", s.a * 1e4, "cm²")
                .row("Second moment about the strong axis", s.iy * 1e8, "cm⁴")
                .row("Second moment about the weak axis", s.iz * 1e8, "cm⁴")
                .row("Elastic section modulus", s.wy * 1e6, "cm³")
                .row("Plastic section modulus", s.wpl * 1e6, "cm³")
                .row("Radius of gyration", s.ry * 1e3, "mm"))
        },
    },
    Tool {
        id: "section-i",
        group: Group::Structures,
        title: "I or H section",
        summary: "Section properties of a welded I or H profile from its plate sizes (root radii are not included).",
        inputs: &[
            input("h", "Overall depth", "mm", 300.0),
            input("b", "Flange width", "mm", 150.0),
            input("tw", "Web thickness", "mm", 7.1),
            input("tf", "Flange thickness", "mm", 10.7),
        ],
        run: |v| {
            let s = mech::i_section(
                v.get("h") * 1e-3,
                v.get("b") * 1e-3,
                v.get("tw") * 1e-3,
                v.get("tf") * 1e-3,
            )?;
            Ok(Report::default()
                .row("Area", s.a * 1e4, "cm²")
                .row("Second moment about the strong axis", s.iy * 1e8, "cm⁴")
                .row("Second moment about the weak axis", s.iz * 1e8, "cm⁴")
                .row("Elastic section modulus", s.wy * 1e6, "cm³")
                .row("Plastic section modulus", s.wpl * 1e6, "cm³")
                .row("Radius of gyration", s.ry * 1e3, "mm")
                .row("Web shear area", s.av * 1e4, "cm²"))
        },
    },
    Tool {
        id: "bending-stress",
        group: Group::Structures,
        title: "Axial, bending and shear stress",
        summary: "Normal stress at the top and bottom fibres and average shear stress of a section carrying an axial force, a moment and a shear.",
        inputs: &[
            input("n", "Axial force (tension +)", "kN", 100.0),
            input("m", "Bending moment (sagging +)", "kN·m", 90.0),
            input("v", "Shear force", "kN", 60.0),
            input("area", "Area", "cm²", 53.8),
            input("i", "Second moment of area", "cm⁴", 8356.0),
            input("ctop", "Distance to the top fibre", "mm", 150.0),
            input("cbottom", "Distance to the bottom fibre", "mm", 150.0),
            input("av", "Shear area", "cm²", 21.3),
        ],
        run: |v| {
            let c = mech::combined(
                v.get("n") * 1e3,
                v.get("m") * 1e3,
                v.get("v") * 1e3,
                mech::Cross {
                    area: v.get("area") * 1e-4,
                    inertia: v.get("i") * 1e-8,
                    c_top: v.get("ctop") * 1e-3,
                    c_bottom: v.get("cbottom") * 1e-3,
                    shear_area: v.get("av") * 1e-4,
                },
            )?;
            Ok(Report::default()
                .row("Stress at the top fibre", c.top / 1e6, "MPa")
                .row("Stress at the bottom fibre", c.bottom / 1e6, "MPa")
                .row("Average shear stress", c.shear / 1e6, "MPa"))
        },
    },
    Tool {
        id: "shaft",
        group: Group::Structures,
        title: "Shaft in torsion",
        summary: "Torque from power and speed, the surface shear stress and the angle of twist of a solid or hollow shaft.",
        inputs: &[
            input("power", "Power", "kW", 100.0),
            input("rpm", "Speed", "rpm", 1500.0),
            input("d", "Outer diameter", "mm", 60.0),
            input("di", "Bore (0 for solid)", "mm", 0.0),
            input("length", "Length", "m", 1.0),
            input("g", "Shear modulus", "GPa", 80.0),
        ],
        run: |v| {
            let s = mech::shaft(
                v.get("power") * 1e3,
                v.get("rpm"),
                v.get("d") * 1e-3,
                v.get("di") * 1e-3,
                v.get("length"),
                v.get("g") * 1e9,
            )?;
            Ok(Report::default()
                .row("Torque", s.torque, "N·m")
                .row("Polar second moment", s.j * 1e8, "cm⁴")
                .row("Shear stress", s.tau / 1e6, "MPa")
                .row("Angle of twist", s.twist.to_degrees(), "deg"))
        },
    },
    Tool {
        id: "vessel",
        group: Group::Structures,
        title: "Thin-walled pressure vessel",
        summary: "Hoop and longitudinal stress of a cylinder and the stress of a sphere under internal pressure.",
        inputs: &[
            input("p", "Internal gauge pressure", "MPa", 1.0),
            input("d", "Mean diameter", "mm", 1000.0),
            input("t", "Wall thickness", "mm", 10.0),
        ],
        run: |v| {
            let r = mech::vessel(v.get("p") * 1e6, v.get("d") * 1e-3, v.get("t") * 1e-3)?;
            let report = Report::default()
                .row("Hoop stress", r.hoop / 1e6, "MPa")
                .row("Longitudinal stress", r.axial / 1e6, "MPa")
                .row("Sphere stress", r.sphere / 1e6, "MPa")
                .row("Von Mises stress of the cylinder", r.von_mises / 1e6, "MPa");
            Ok(if v.get("d") / v.get("t") < 20.0 {
                report.note("The diameter is under 20 wall thicknesses: the thin-wall formulas are no longer accurate, use Lamé's thick-wall solution.")
            } else {
                report
            })
        },
    },
    Tool {
        id: "thermal-stress",
        group: Group::Structures,
        title: "Thermal expansion and restrained stress",
        summary: "How far a bar grows with temperature, and the stress it carries when both ends are held.",
        inputs: &[
            input("length", "Length", "m", 2.0),
            input("e", "Young's modulus", "GPa", 210.0),
            input("alpha", "Expansion coefficient", "1e-6/K", 12.0),
            input("dt", "Temperature change", "K", 50.0),
        ],
        run: |v| {
            let t = mech::thermal(
                v.get("length"),
                v.get("e") * 1e9,
                v.get("alpha") * 1e-6,
                v.get("dt"),
            )?;
            Ok(Report::default()
                .row("Free expansion", t.expansion * 1e3, "mm")
                .row("Thermal strain", t.strain * 1e6, "µε")
                .row("Stress when held at both ends", t.restrained / 1e6, "MPa"))
        },
    },
    Tool {
        id: "spring",
        group: Group::Structures,
        title: "Helical compression spring",
        summary: "Stiffness, deflection and Wahl-corrected shear stress of a round-wire coil spring.",
        inputs: &[
            input("g", "Shear modulus", "GPa", 79.3),
            input("d", "Wire diameter", "mm", 4.0),
            input("dm", "Mean coil diameter", "mm", 32.0),
            input("n", "Active coils", "", 8.0),
            input("f", "Load", "N", 100.0),
        ],
        run: |v| {
            let s = mech::spring(
                v.get("g") * 1e9,
                v.get("d") * 1e-3,
                v.get("dm") * 1e-3,
                v.get("n"),
                v.get("f"),
            )?;
            Ok(Report::default()
                .row("Spring rate", s.rate * 1e-3, "N/mm")
                .row("Spring index", s.index, "")
                .row("Wahl factor", s.wahl, "")
                .row("Deflection", s.deflection * 1e3, "mm")
                .row("Shear stress", s.stress / 1e6, "MPa"))
        },
    },
];

/// Parses `name=value` arguments into the pairs [`Tool::run`] takes.
pub fn parse_settings(settings: &[&str]) -> Result<Vec<(String, f64)>> {
    settings
        .iter()
        .map(|s| {
            let (name, value) = s.split_once('=').ok_or_else(|| Error::Domain {
                what: format!("'{s}' is not NAME=VALUE"),
            })?;
            let number: f64 = value.trim().parse().map_err(|_| Error::Domain {
                what: format!("'{value}' in '{s}' is not a number"),
            })?;
            Ok((name.trim().to_owned(), number))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(report: &Report, label: &str) -> f64 {
        report
            .rows
            .iter()
            .find(|r| r.label == label)
            .map(|r| r.value)
            .unwrap_or(f64::NAN)
    }

    #[test]
    fn every_tool_runs_on_its_defaults() {
        for tool in tools() {
            let result = tool.run(&[]);
            assert!(
                result.is_ok(),
                "{} failed on its defaults: {result:?}",
                tool.id
            );
            let report = result.unwrap_or_default();
            assert!(!report.rows.is_empty(), "{} returned nothing", tool.id);
            for row in &report.rows {
                assert!(
                    row.value.is_finite(),
                    "{}: {} = {}",
                    tool.id,
                    row.label,
                    row.value
                );
            }
        }
    }

    #[test]
    fn ids_are_unique_and_every_group_has_tools() {
        let mut ids: Vec<_> = tools().iter().map(|t| t.id).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len());
        for g in Group::ALL {
            assert!(
                tools().iter().any(|t| t.group == g),
                "{} has no tool",
                g.title()
            );
        }
        assert!(find("normal-shock").is_some() && find("nope").is_none());
    }

    #[test]
    fn a_tool_rejects_unknown_names_and_non_finite_numbers() {
        let tool = find("isa").unwrap();
        assert!(tool.run(&[("height".into(), 1.0)]).is_err());
        assert!(tool.run(&[("altitude".into(), f64::NAN)]).is_err());
        assert!(tool.run(&[("altitude".into(), f64::INFINITY)]).is_err());
        // The last of two values for one name wins.
        let r = tool
            .run(&[("altitude".into(), 0.0), ("altitude".into(), 11_000.0)])
            .unwrap();
        assert!((value(&r, "Temperature") - 216.65).abs() < 1e-6);
    }

    #[test]
    fn hostile_inputs_are_errors_never_panics() {
        for tool in tools() {
            for hostile in [0.0, -1.0, 1e300, -1e300, 1e-300] {
                for input in tool.inputs {
                    let _ = tool.run(&[(input.name.to_owned(), hostile)]);
                }
            }
        }
    }

    #[test]
    fn the_catalogue_reproduces_the_textbook_tables() {
        // NACA 1135 / Anderson table: Mach 2 normal shock, gamma 1.4.
        let r = find("normal-shock")
            .unwrap()
            .run(&[("mach".into(), 2.0)])
            .unwrap();
        assert!((value(&r, "Downstream Mach") - 0.5774).abs() < 1e-4);
        assert!((value(&r, "p2 / p1") - 4.5).abs() < 1e-9);
        assert!((value(&r, "p02 / p01") - 0.7209).abs() < 1e-4);
        // Mach 2 isentropic: p0/p = 7.824, A/A* = 1.6875.
        let r = find("isentropic").unwrap().run(&[]).unwrap();
        assert!((value(&r, "p0 / p") - 7.824).abs() < 1e-3);
        assert!((value(&r, "A / A*") - 1.6875).abs() < 1e-4);
        // Mach 2, 10° wedge: beta = 39.31°, M2 = 1.641, p2/p1 = 1.707 (Anderson).
        let r = find("oblique-shock").unwrap().run(&[]).unwrap();
        assert!((value(&r, "Wave angle β") - 39.31).abs() < 0.02);
        assert!((value(&r, "Downstream Mach") - 1.641).abs() < 2e-3);
        // Hohmann 300 km to GEO by hand: 2425.7 + 1467.3 = 3893 m/s, over 5.27 hours.
        let r = find("hohmann").unwrap().run(&[]).unwrap();
        assert!(
            (value(&r, "Total Δv") - 3_893.0).abs() < 5.0,
            "{}",
            value(&r, "Total Δv")
        );
        assert!((value(&r, "Transfer time") - 5.27).abs() < 0.05);
    }

    #[test]
    fn the_structures_tools_give_the_textbook_numbers() {
        let r = find("beam-simple").unwrap().run(&[]).unwrap();
        assert!((value(&r, "Left reaction") - 60.0).abs() < 1e-9);
        assert!((value(&r, "Largest bending moment") - 90.0).abs() < 1e-3);
        assert!((value(&r, "Largest deflection") - 19.23).abs() < 0.02);
        let r = find("mohr").unwrap().run(&[]).unwrap();
        assert!((value(&r, "Principal stress σ1") - 87.08).abs() < 0.01);
        let r = find("vessel").unwrap().run(&[]).unwrap();
        assert!((value(&r, "Hoop stress") - 50.0).abs() < 1e-9);
        let r = find("shaft").unwrap().run(&[]).unwrap();
        assert!((value(&r, "Torque") - 636.62).abs() < 0.01);
    }

    #[test]
    fn settings_parse_into_pairs() {
        assert_eq!(
            parse_settings(&["mach=2", " theta = 10 "]).unwrap(),
            vec![("mach".to_owned(), 2.0), ("theta".to_owned(), 10.0)]
        );
        assert!(parse_settings(&["mach"]).is_err());
        assert!(parse_settings(&["mach=fast"]).is_err());
    }
}

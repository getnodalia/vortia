// SPDX-License-Identifier: MIT OR Apache-2.0
//! The temperature of a periodic flow that is being heated or cooled.
//!
//! The flow repeats itself every period but its temperature does not: each period leaves it
//! warmer. What does repeat, far from the inlet, is its shape, and that is enough to know what
//! the next period looks like from this one (Patankar, Liu and Sparrow, *J. Heat Transfer* 99,
//! 1977):
//!
//! - when the walls give a **known heat flux**, every period adds the same: the temperature one
//!   period on is this one plus a constant, the heat the walls put in over what the flow carries;
//! - when they are all at **one temperature** `T_w`, every period takes the same share off what
//!   is left: `T − T_w` one period on is this one times a number below 1, which is found on the
//!   way from the heat that goes through the walls.
//!
//! `constant/periodicHeat` turns this on and gives `bulkTemperature`, the mean temperature of the
//! flow (weighted by what it carries) where it enters the period. The equation is the usual one
//! for the real temperature; only the faces across the period see their neighbour moved on or
//! back by one period, and they do so in the matrix, not from the iteration before. Without that
//! file a periodic `T` is one that repeats as it is.
//!
//! The number that takes one period into the next is kept in `<time>/uniform/periodicHeat`.
//!
//! A flow that changes in time is taken to do the same in every period at once, as its velocity
//! already is, and the number that takes one period into the next is still one for the whole run:
//! with a known heat flux it is the same as ever, and with walls at one temperature it is the one
//! that keeps the heat in the period from growing or dying away in the long run, from means over
//! time of the heat that leaves it and of what the walls take. A shift of the temperature in the
//! first case, or a factor on `T − T_w` in the second, changes nothing in the equation when it is
//! put on the past as well; that is what brings the bulk temperature to the one asked for, over
//! the time the flow takes to cross the period. What it is at one instant goes up and down.

use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FoamFile};
use vortia_fv::limited::{self, GradScheme};
use vortia_fv::{FvGeometry, ScalarMatrix, correction};
use vortia_mesh::PolyMesh;

use crate::case::{Case, read_dict};
use crate::error::{Result, SolverError};
use crate::marching::write_state;
use crate::rans::{EquationSetup, Kind, ModelField};

const FILE: &str = "periodicHeat";

/// The most a solve may keep of the equation. With a heat flux on every wall the temperature is
/// only known up to a constant and the bare equation has no single answer; this holds it near the
/// one before, and the constant is put right afterwards.
const MOST_RELAXED: f64 = 0.98;

/// The neighbour of a face across the period as its owner sees it: `a T + b`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Next {
    a: f64,
    b: f64,
}

/// How the temperature changes from one period to the next.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    /// It rises by this.
    Rise(f64),
    /// What it lacks to reach `wall` is multiplied by `ratio`.
    Ratio { wall: f64, ratio: f64 },
}

impl Law {
    /// How something `periods` further along the flow is seen from here.
    fn next(self, periods: f64) -> Next {
        match self {
            Self::Rise(rise) => Next {
                a: 1.0,
                b: rise * periods,
            },
            Self::Ratio { wall, ratio } => {
                let a = ratio.powf(periods);
                Next {
                    a,
                    b: wall * (1.0 - a),
                }
            }
        }
    }
}

/// How far the ratio goes towards what each iteration asks for (Aitken's relaxation).
///
/// The slower the flow, the more its temperature answers to the ratio: where little of the heat is
/// left after a period, taking each answer whole swings around the right one for ever. How much the
/// answer changed over the last change of the ratio says how far to go.
#[derive(Debug, Clone, Copy)]
struct Steps {
    share: f64,
    /// The ratio before and how far its answer was from it.
    last: Option<(f64, f64)>,
}

impl Steps {
    const NEW: Self = Self {
        share: 0.5,
        last: None,
    };

    /// The ratio to go on with from `now`, when the balance of the heat gives `asked`.
    fn next(&mut self, now: f64, asked: f64) -> f64 {
        let off = asked - now;
        if let Some((before, was)) = self.last {
            let share = (now - before) / (was - off);
            if share.is_finite() {
                self.share = if share > 0.0 {
                    share.clamp(0.05, 1.0)
                } else {
                    1.0
                };
            }
        }
        self.last = Some((now, off));
        // The first iterations are far from it.
        (now + self.share * off).clamp(0.5 * now, 2.0 * now)
    }
}

pub(crate) struct PeriodicHeat {
    bulk: f64,
    law: Law,
    steps: Steps,
    across: Vec<Across>,
    /// The relaxation the case asks for, which a run in time keeps.
    relax: Option<f64>,
    /// The bulk temperature on the way in, as the last solve left it.
    now: f64,
    /// A run in time's means.
    means: Option<Means>,
}

/// Heat through the period, over the temperature of the walls, averaged over time.
#[derive(Debug, Clone, Copy, Default)]
struct Means {
    leaves: f64,
    taken: f64,
    /// How much time they have seen.
    time: f64,
}

impl Means {
    /// Takes in a step of `dt`. `crossing` is the time the flow takes to cross the period; the
    /// means go back over that and half of the time so far, so that the start is forgotten.
    fn take(&mut self, (leaves, taken): (f64, f64), dt: f64, crossing: f64) {
        self.time += dt;
        let new = if self.time > dt {
            (dt / (crossing + 0.5 * self.time)).min(1.0)
        } else {
            1.0
        };
        self.leaves += new * (leaves - self.leaves);
        self.taken += new * (taken - self.taken);
    }

    /// The ratio with which as much heat enters as leaves and is taken.
    fn ratio(&self) -> f64 {
        self.leaves / (self.leaves + self.taken)
    }
}

/// `a T + b` for every temperature of a run in time, its past included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Moved {
    a: f64,
    b: f64,
}

impl Moved {
    pub(crate) fn on(self, t: f64) -> f64 {
        self.a * t + self.b
    }
}

/// Which way the flow goes from one period to the next, and how much of it there is.
struct Through {
    period: Vec3,
    flow: f64,
}

/// A face across a period, as the last equation had it.
struct Across {
    face: usize,
    /// How many periods along the flow the neighbour is seen from the owner: 1, −1, or 0 for the
    /// sides the flow does not go through.
    periods: f64,
    next: Next,
    /// The heat that leaves the owner is `upper T_N − lower T_P + explicit`, with the neighbour's
    /// temperature as the owner sees it.
    lower: f64,
    upper: f64,
    explicit: f64,
}

/// What `start` keeps of a run before.
fn kept(start: &Path) -> Option<Dictionary> {
    let file = FoamFile::open(start.join("uniform").join(FILE)).ok()?;
    file.dictionary().ok().map(|(_, d)| d)
}

fn setup(what: impl std::fmt::Display) -> SolverError {
    SolverError::Setup(format!("constant/{FILE}: {what}"))
}

impl PeriodicHeat {
    /// The case's, when it has the file. `t` and `equation` are the temperature's.
    pub(crate) fn read(
        case: &Case,
        mesh: &PolyMesh,
        start: &Path,
        t: &ModelField,
        equation: &mut EquationSetup,
    ) -> Result<Option<Self>> {
        let path = case.constant_file(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        if mesh.periodic_pairs().is_empty() {
            return Err(setup("the mesh has no periodic sides"));
        }
        if mesh.periodic_pairs().iter().any(|p| p.turns.is_some()) {
            return Err(setup(
                "the periodic sides turn into each other: only sides moved along a line can repeat a rise in temperature",
            ));
        }
        let bulk = read_dict(&path)?
            .scalar("bulkTemperature")
            .filter(|t| t.is_finite())
            .ok_or_else(|| setup("bulkTemperature must be a number"))?;
        let gradients = [
            Some(equation.grad),
            equation.convection.interpolation.grad_scheme(),
        ];
        if gradients
            .iter()
            .flatten()
            .any(|&g| g != GradScheme::GaussLinear)
        {
            return Err(setup("grad(T) must be Gauss linear"));
        }

        let mut wall: Option<f64> = None;
        let mut heated = false;
        for (patch, kind) in mesh.patches().iter().zip(&t.kinds) {
            match kind {
                _ if patch.size == 0 => {}
                Kind::Fixed(values) => {
                    for &v in values {
                        let first = *wall.get_or_insert(v);
                        if (v - first).abs() > 1.0e-9 * first.abs().max(1.0) {
                            return Err(setup(format_args!(
                                "every wall with a fixed temperature must have the same one; '{}' has {v} and another has {first}",
                                patch.name
                            )));
                        }
                    }
                }
                Kind::HeatFlux { flux, .. } => heated |= flux.iter().any(|&q| q != 0.0),
                Kind::ZeroGradient | Kind::Empty => {}
                _ => {
                    return Err(setup(format_args!(
                        "patch '{}' must have a fixed temperature, a heat flux or none",
                        patch.name
                    )));
                }
            }
        }
        let kept = kept(start);
        let kept = |key: &str| {
            let d = kept.as_ref()?;
            d.scalar(key).filter(|v| v.is_finite())
        };
        let law = match wall {
            Some(_) if heated => {
                return Err(setup(
                    "walls with a fixed temperature and walls with a heat flux cannot go together",
                ));
            }
            Some(wall) if (wall - bulk).abs() < 1.0e-9 * wall.abs().max(1.0) => {
                return Err(setup("the flow comes in at the temperature of the walls"));
            }
            Some(wall) => Law::Ratio {
                wall,
                ratio: kept("ratio").filter(|&r| r > 0.0).unwrap_or(1.0),
            },
            None => Law::Rise(kept("rise").unwrap_or(0.0)),
        };
        let relax = equation.relax;
        equation.relax = Some(relax.unwrap_or(1.0).min(MOST_RELAXED));
        Ok(Some(Self {
            bulk,
            law,
            steps: Steps::NEW,
            across: Vec::new(),
            relax,
            now: bulk,
            means: None,
        }))
    }

    /// Prepares a run in time, going on from the means kept in `start`.
    pub(crate) fn make_transient(&mut self, start: &Path, equation: &mut EquationSetup) {
        // The time term is enough to hold the temperature.
        equation.relax = self.relax;
        let kept = kept(start);
        let number = |key: &str| {
            let d = kept.as_ref()?;
            d.scalar(key).filter(|v| v.is_finite())
        };
        self.means = Some(
            match (number("leaves"), number("taken"), number("averaged")) {
                (Some(leaves), Some(taken), Some(time)) if time > 0.0 => Means {
                    leaves,
                    taken,
                    time,
                },
                _ => Means::default(),
            },
        );
    }

    /// The bulk temperature on the way in, as the last solve left it.
    pub(crate) fn bulk_now(&self) -> f64 {
        self.now
    }

    /// The pair of sides the flow goes through. `None` while there is no flow.
    fn through(mesh: &PolyMesh, phi: &[f64]) -> Result<Option<Through>> {
        let mut best: Option<Through> = None;
        let mut gross = 0.0;
        for pair in mesh.periodic_pairs() {
            let (mut flow, mut size) = (0.0, 0.0);
            for (f, across) in mesh.joined_faces() {
                let shift = across.shift;
                let side = shift.dot(pair.shift) / pair.shift.dot(pair.shift);
                // A face of this pair, not of another.
                if (shift - pair.shift * side).norm() < 1.0e-6 * pair.shift.norm() {
                    let phi = phi.get(f).copied().unwrap_or(0.0);
                    flow += phi * side.signum();
                    size += phi.abs();
                }
            }
            gross += size;
            if best.as_ref().is_none_or(|b| flow.abs() > b.flow) {
                best = Some(Through {
                    period: pair.shift * flow.signum(),
                    flow: flow.abs(),
                });
            }
        }
        let Some(best) = best.filter(|b| b.flow > 1.0e-9 * gross) else {
            return Ok(None);
        };
        for pair in mesh.periodic_pairs() {
            let along = pair.shift.dot(best.period).abs();
            let same = (pair.shift.norm() * best.period.norm() - along).abs();
            if along.min(same) > 1.0e-6 * pair.shift.norm() * best.period.norm() {
                return Err(setup(
                    "the other periodic sides must be square to the ones the flow goes through",
                ));
            }
        }
        Ok(Some(best))
    }

    /// The equation of `T`, with what is across the period where it will be. `None` while there
    /// is no flow to carry the heat.
    pub(crate) fn equation(
        &mut self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        t: &ModelField,
        setup: &EquationSetup,
        (phi, gamma): (&[f64], &[f64]),
    ) -> Result<Option<ScalarMatrix>> {
        let Some(through) = Self::through(mesh, phi)? else {
            return Ok(None);
        };
        if let Law::Rise(rise) = &mut self.law {
            *rise = given(mesh, fv, t) / through.flow;
        }
        let bc = t.boundary(mesh);
        let scheme = setup.convection.interpolation;
        let mut m = ScalarMatrix::convection(mesh, fv, &bc, phi, scheme)?;
        if setup.convection.bounded {
            m.bound_convection(mesh, fv, phi);
        }
        let sn_grad = setup.sn_grad.without_correction();
        m.sub(&ScalarMatrix::laplacian(mesh, fv, &bc, gamma, sn_grad)?);
        setup.add_ddt(&mut m, fv);

        let length = through.period.dot(through.period);
        self.across.clear();
        for (face, across) in mesh.joined_faces() {
            let periods = (across.shift.dot(through.period) / length).round();
            self.across.push(Across {
                face,
                periods,
                next: self.law.next(periods),
                lower: at(&m.ldu.lower, face),
                upper: at(&m.ldu.upper, face),
                explicit: 0.0,
            });
        }
        let explicit = self.corrections((mesh, fv), t, setup, (phi, gamma));
        correction::subtract_divergence(&mut m.ldu.source, mesh, &explicit);
        for x in &mut self.across {
            x.explicit = at(&explicit, x.face);
            let Next { a, b } = x.next;
            let add = |v: &mut Vec<f64>, i: Option<&usize>, by: f64| {
                if let Some(slot) = i.and_then(|&i| v.get_mut(i)) {
                    *slot += by;
                }
            };
            let (owner, neighbour) = (mesh.owner().get(x.face), mesh.neighbour().get(x.face));
            add(&mut m.ldu.source, owner, -x.upper * b);
            let back = x.lower * b / a + x.explicit * (1.0 / a - 1.0);
            add(&mut m.ldu.source, neighbour, back);
            if let Some(upper) = m.ldu.upper.get_mut(x.face) {
                *upper *= a;
            }
            if let Some(lower) = m.ldu.lower.get_mut(x.face) {
                *lower /= a;
            }
        }
        Ok(Some(m))
    }

    /// What the schemes add to the heat through each internal face from the gradients of the
    /// iteration before, from the owner to the neighbour and as the owner sees it.
    fn corrections(
        &self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        t: &ModelField,
        setup: &EquationSetup,
        (phi, gamma): (&[f64], &[f64]),
    ) -> Vec<f64> {
        let upwind = setup.convection.interpolation.grad_scheme().is_some();
        let mut out = vec![0.0; mesh.n_internal_faces()];
        if !upwind && !setup.is_corrected() {
            return out;
        }
        let g = self.gradient(mesh, fv, t);
        let cell = |i: Option<&usize>| i.and_then(|&i| t.cells.get(i)).copied().unwrap_or(0.0);
        if upwind {
            let corr = limited::correction_from(mesh, fv, phi, &g);
            for ((o, c), &phi) in out.iter_mut().zip(&corr).zip(phi) {
                *o = c * phi;
            }
            for x in &self.across {
                // The upwind cell's own gradient, when that cell is the neighbour.
                if at(phi, x.face) <= 0.0
                    && let Some(o) = out.get_mut(x.face)
                {
                    *o *= x.next.a;
                }
            }
        }
        if setup.is_corrected() {
            let mut corr = correction::sn_grad_correction(mesh, fv, &g);
            if let Some(k) = setup.limit {
                corr = correction::limit_correction(mesh, fv, &t.cells, &corr, k, f64::abs);
            }
            for x in &self.across {
                let gradient = |i: Option<&usize>| i.and_then(|&i| g.get(i)).copied();
                let (o, n) = (mesh.owner().get(x.face), mesh.neighbour().get(x.face));
                let (Some(own), Some(other), Some(&along)) =
                    (gradient(o), gradient(n), fv.corr_vecs.get(x.face))
                else {
                    continue;
                };
                let w = at(&fv.weights, x.face);
                let mut c = along.dot(own * w + other * ((1.0 - w) * x.next.a));
                if let Some(k) = setup.limit {
                    let other = x.next.a * cell(n) + x.next.b;
                    let steep = ((other - cell(o)) * at(&fv.non_orth_delta_coeffs, x.face)).abs();
                    c *= (k * steep / ((1.0 - k) * c.abs() + 1.0e-15)).min(1.0);
                }
                if let Some(slot) = corr.get_mut(x.face) {
                    *slot = c;
                }
            }
            let flux = correction::scale_by_gamma_mag_sf(fv, gamma, &corr);
            for (o, f) in out.iter_mut().zip(&flux) {
                *o -= f;
            }
        }
        out
    }

    /// `Gauss linear`'s gradient of `T`, each cell seeing its neighbours where they are.
    fn gradient(&self, mesh: &PolyMesh, fv: &FvGeometry, t: &ModelField) -> Vec<Vec3> {
        let mut g = limited::grad(GradScheme::GaussLinear, mesh, fv, &t.cells, &t.faces);
        for x in &self.across {
            let (Some(&o), Some(&n), Some(&area)) = (
                mesh.owner().get(x.face),
                mesh.neighbour().get(x.face),
                fv.geo.face_areas.get(x.face),
            ) else {
                continue;
            };
            let (own, other) = (at(&t.cells, o), at(&t.cells, n));
            let w = at(&fv.weights, x.face);
            let Next { a, b } = x.next;
            let ahead = (1.0 - w) * (a * other + b - other);
            let behind = w * ((own - b) / a - own);
            for (c, by) in [(o, ahead), (n, -behind)] {
                if let (Some(g), Some(&v)) = (g.get_mut(c), fv.volumes().get(c)) {
                    *g = *g + area * (by / v);
                }
            }
        }
        g
    }

    /// Puts the temperature where the case has it on the way in, and finds the ratio that goes
    /// with it. After a step of `dt` in time it goes part of the way, and gives what has to be
    /// done to the past.
    pub(crate) fn settle(
        &mut self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        t: &mut ModelField,
        (phi, gamma, delta): (&[f64], &[f64], &[f64]),
        dt: f64,
        log: &mut dyn FnMut(&str),
    ) -> Result<Option<Moved>> {
        let Some(through) = Self::through(mesh, phi)? else {
            return Ok(None);
        };
        // The temperature the flow carries into the period, and the heat that leaves it, conduction
        // included, over the temperature of the walls. The heat that enters would do as well, but
        // it is worked out with the ratio of the iteration before, and when little of the heat is
        // left after a period the two then swing around the answer.
        let (mut carried, mut leaves) = (0.0, 0.0);
        let wall = match self.law {
            Law::Ratio { wall, .. } => wall,
            Law::Rise(_) => 0.0,
        };
        for x in self.across.iter().filter(|x| x.periods != 0.0) {
            let cell = |c: &[usize]| c.get(x.face).map_or(0.0, |&c| at(&t.cells, c));
            let own = cell(mesh.owner());
            let other = x.next.a * cell(mesh.neighbour()) + x.next.b;
            let w = at(&fv.weights, x.face);
            let mut value = w * own + (1.0 - w) * other;
            let phi = at(phi, x.face);
            let mut heat = x.upper * other - x.lower * own + x.explicit - phi * wall;
            // The owner is where the flow leaves when the next period is ahead of it.
            if x.periods > 0.0 {
                value = (value - x.next.b) / x.next.a;
            } else {
                heat /= x.next.a;
            }
            carried += phi * x.periods * value;
            leaves += heat * x.periods;
        }
        let bulk = carried / through.flow;
        // How far to go to the bulk temperature asked for: all the way but in time.
        let crossing = fv.volumes().iter().sum::<f64>() / through.flow;
        let share = match self.means {
            Some(_) => (dt / crossing).min(1.0),
            None => 1.0,
        };
        let moved = match &mut self.law {
            Law::Rise(_) => Moved {
                a: 1.0,
                b: share * (self.bulk - bulk),
            },
            Law::Ratio { wall, ratio } => {
                let taken = taken(mesh, fv, t, gamma, delta);
                let scale = ((self.bulk - *wall) / (bulk - *wall)).powf(share);
                let asked = match &mut self.means {
                    Some(means) => {
                        means.take((leaves, taken), dt, crossing);
                        let asked = means.ratio();
                        // They are of the temperature as it will be.
                        means.leaves *= scale;
                        means.taken *= scale;
                        asked
                    }
                    None => leaves / (leaves + taken),
                };
                if !(scale.is_finite() && asked.is_finite()) {
                    return Err(SolverError::Setup(
                        "the periodic temperature went to that of the walls".into(),
                    ));
                }
                *ratio = match self.means {
                    Some(_) => asked.clamp(0.5 * *ratio, 2.0 * *ratio),
                    None => self.steps.next(*ratio, asked),
                };
                Moved {
                    a: scale,
                    b: *wall * (1.0 - scale),
                }
            }
        };
        for v in t.cells.iter_mut().chain(t.faces.iter_mut().flatten()) {
            *v = moved.on(*v);
        }
        self.now = moved.on(bulk);
        let next = match self.law {
            Law::Rise(rise) => self.now + rise,
            Law::Ratio { wall, ratio } => wall + (self.now - wall) * ratio,
        };
        log(&format!(
            "Periodic heat: bulk temperature {:.6} in, {next:.6} out\n",
            self.now
        ));
        Ok(Some(moved))
    }

    pub(crate) fn write(&self, case: &Path, name: &str) -> Result<()> {
        let (key, value) = match self.law {
            Law::Rise(rise) => ("rise", rise),
            Law::Ratio { ratio, .. } => ("ratio", ratio),
        };
        let means = match (self.law, self.means) {
            (Law::Ratio { .. }, Some(m)) => format!(
                "leaves {:e};\ntaken {:e};\naveraged {:e};\n",
                m.leaves, m.taken, m.time
            ),
            _ => String::new(),
        };
        let text = format!(
            "FoamFile\n{{\n    version 2.0;\n    format ascii;\n    class dictionary;\n    \
             location \"{name}/uniform\";\n    object {FILE};\n}}\n\n{key} {value:e};\n{means}"
        );
        write_state(&case.join(name).join("uniform").join(FILE), &text)
    }
}

/// What the walls with a heat flux put into the flow, over its `ρ c_p`.
fn given(mesh: &PolyMesh, fv: &FvGeometry, t: &ModelField) -> f64 {
    let mut sum = 0.0;
    for (patch, kind) in mesh.patches().iter().zip(&t.kinds) {
        if let Kind::HeatFlux { flux, .. } = kind {
            for (i, f) in patch.faces().enumerate() {
                let q = flux.get(i).or(flux.first()).copied().unwrap_or(0.0);
                sum += q * fv.geo.face_areas.get(f).map_or(0.0, |s| s.norm());
            }
        }
    }
    sum
}

/// What the walls with a fixed temperature take out of the flow, over its `ρ c_p`.
fn taken(mesh: &PolyMesh, fv: &FvGeometry, t: &ModelField, gamma: &[f64], delta: &[f64]) -> f64 {
    let mut sum = 0.0;
    for (patch, kind) in mesh.patches().iter().zip(&t.kinds) {
        if let Kind::Fixed(values) = kind {
            for (f, &wall) in patch.faces().zip(values) {
                let inside = mesh.owner().get(f).map_or(wall, |&c| at(&t.cells, c));
                sum += at(gamma, f) * at(delta, f) * at(&fv.mag_sf, f) * (inside - wall);
            }
        }
    }
    sum
}

fn at(v: &[f64], i: usize) -> f64 {
    v.get(i).copied().unwrap_or(0.0)
}

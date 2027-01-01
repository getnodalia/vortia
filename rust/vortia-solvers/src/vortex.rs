// SPDX-License-Identifier: MIT OR Apache-2.0
//! The far field of a body that lifts, in two dimensions.
//!
//! Seen from afar a wing section with a lift `L` per metre of span is a vortex of circulation
//! `Γ = L / (ρ U)` (Kutta and Joukowski), and the velocity it adds only falls with the distance.
//! Twenty chords away, holding the undisturbed stream instead takes away that upwash ahead and
//! downwash behind: the section sees a smaller angle of attack, and its lift, tilted back by it,
//! counts as drag. This adds the vortex to the velocity held on the boundary, and to the pressure
//! held on it what Bernoulli's equation makes of it. It is the usual correction for an airfoil in
//! free air (Thomas and Salas, *AIAA J.* 24, 1986, without their compressible part).
//!
//! `constant/farFieldVortex` turns it on, with `patches`, the `centre` of the vortex, the
//! undisturbed `flowVelocity`, the `span` of the mesh and the undisturbed `pressure` (0 unless it
//! says so). The lift is the one the first `forceCoeffs` of the case recorded last. The file is
//! Vortia's own, and OpenFOAM ignores it.

use vortia_core::Vec3;
use vortia_foamfile::Value;
use vortia_fv::{Boundary, FvGeometry, ScalarBc, VectorBc, VectorBoundary};
use vortia_mesh::PolyMesh;

use crate::case::{Case, read_dict};
use crate::error::{Result, SolverError};

const FILE: &str = "farFieldVortex";

/// How much of the way to the last lift the vortex goes in an iteration. It answers little to it;
/// this is for the first ones, when the lift is not one yet.
const SHARE: f64 = 0.1;

/// The most the vortex may turn or change the stream, over its speed.
const MOST: f64 = 0.2;

pub(crate) struct Vortex {
    /// The boundary faces it is held on, with their patch and what a circulation of 1 adds.
    patches: Vec<(usize, Vec<Vec3>)>,
    stream: Vec3,
    pressure: f64,
    span: f64,
    circulation: f64,
}

fn setup(what: impl std::fmt::Display) -> SolverError {
    SolverError::Setup(format!("constant/{FILE}: {what}"))
}

impl Vortex {
    /// The case's, when it has the file.
    pub(crate) fn read(
        case: &Case,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        (p, u): (&Boundary, &VectorBoundary),
        lifts: bool,
    ) -> Result<Option<Self>> {
        let path = case.constant_file(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        if !lifts {
            return Err(setup("it needs a forceCoeffs among the functions"));
        }
        let d = read_dict(&path)?;
        let vector = |key: &str| {
            let list = d.values(key)?.last()?.as_list()?;
            let v: Option<Vec<f64>> = list.iter().map(Value::as_scalar).collect();
            match v.as_deref() {
                Some(&[x, y, z]) if [x, y, z].iter().all(|c| c.is_finite()) => {
                    Some(Vec3::new(x, y, z))
                }
                _ => None,
            }
        };
        let centre = vector("centre").ok_or_else(|| setup("centre must be a vector"))?;
        let stream = vector("flowVelocity")
            .filter(|v| v.norm() > 0.0 && v.z == 0.0)
            .ok_or_else(|| setup("flowVelocity must be a velocity in the x-y plane"))?;
        let span = d
            .scalar("span")
            .filter(|s| *s > 0.0 && s.is_finite())
            .ok_or_else(|| setup("span must be above zero"))?;
        let names: Vec<&str> = d
            .values("patches")
            .and_then(|v| v.last())
            .and_then(Value::as_list)
            .map(|l| l.iter().filter_map(Value::as_word).collect())
            .unwrap_or_default();
        if names.is_empty() {
            return Err(setup("it needs 'patches'"));
        }
        let mut patches = Vec::new();
        for name in names {
            let found = mesh
                .patches()
                .iter()
                .enumerate()
                .find(|(_, p)| p.name == name);
            let (i, patch) = found.ok_or_else(|| setup(format!("no patch '{name}'")))?;
            let held = matches!(u.conditions.get(i), Some(VectorBc::FixedValue(_)))
                || matches!(p.conditions.get(i), Some(ScalarBc::FixedValue(_)));
            if !held {
                return Err(setup(format!(
                    "'{name}' holds neither the velocity nor the pressure"
                )));
            }
            let mut added = Vec::with_capacity(patch.size);
            for f in patch.faces() {
                let at = fv.geo.face_centres.get(f).copied().unwrap_or_default() - centre;
                let far = at.x * at.x + at.y * at.y;
                if far <= 0.0 {
                    return Err(setup(format!("the centre is on '{name}'")));
                }
                // A lift to the left of the stream comes from a vortex that turns clockwise.
                let turn = 1.0 / (2.0 * std::f64::consts::PI * far);
                added.push(Vec3::new(at.y * turn, -at.x * turn, 0.0));
            }
            patches.push((i, added));
        }
        Ok(Some(Self {
            patches,
            stream,
            pressure: d.scalar("pressure").unwrap_or(0.0),
            span,
            circulation: 0.0,
        }))
    }

    /// Moves the vortex towards the one that gives `lift`, a force over the density across the
    /// whole span, and puts it on the boundary.
    pub(crate) fn update(&mut self, lift: f64, p: &mut Boundary, u: &mut VectorBoundary) {
        let speed = self.stream.norm();
        let asked = lift / (speed * self.span);
        if !asked.is_finite() {
            return;
        }
        let largest = (self.patches.iter())
            .flat_map(|(_, added)| added.iter().map(|v| v.norm()))
            .fold(0.0, f64::max);
        let most = MOST * speed / largest;
        self.circulation += SHARE * (asked - self.circulation);
        self.circulation = self.circulation.clamp(-most, most);
        for (i, added) in &self.patches {
            let velocities = added.iter().map(|&v| self.stream + v * self.circulation);
            if let Some(VectorBc::FixedValue(held)) = u.conditions.get_mut(*i) {
                for (slot, v) in held.iter_mut().zip(velocities.clone()) {
                    *slot = v;
                }
            }
            if let Some(ScalarBc::FixedValue(held)) = p.conditions.get_mut(*i) {
                for (slot, v) in held.iter_mut().zip(velocities) {
                    *slot = self.pressure + 0.5 * (speed * speed - v.dot(v));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vortex(added: Vec<Vec3>) -> Vortex {
        Vortex {
            patches: vec![(0, added.clone()), (1, added)],
            stream: Vec3::new(10.0, 0.0, 0.0),
            pressure: 3.0,
            span: 0.5,
            circulation: 0.0,
        }
    }

    fn held(n: usize) -> (Boundary, VectorBoundary) {
        let zero = Vec3::default();
        (
            Boundary {
                conditions: vec![ScalarBc::ZeroGradient, ScalarBc::FixedValue(vec![0.0; n])],
            },
            VectorBoundary {
                conditions: vec![VectorBc::FixedValue(vec![zero; n]), VectorBc::ZeroGradient],
                assignable: vec![false; 2],
                turning: Vec::new(),
            },
        )
    }

    #[test]
    fn a_lift_turns_the_stream_up_ahead_and_down_behind() {
        // One chord ahead of the centre and one behind.
        let turn = 1.0 / (2.0 * std::f64::consts::PI);
        let mut v = vortex(vec![Vec3::new(0.0, turn, 0.0), Vec3::new(0.0, -turn, 0.0)]);
        let (mut p, mut u) = held(2);
        // 5 m²/s of circulation at 10 m/s across half a metre.
        for _ in 0..400 {
            v.update(25.0, &mut p, &mut u);
        }
        let Some(VectorBc::FixedValue(now)) = u.conditions.first() else {
            panic!("the velocity is held");
        };
        let up = 5.0 * turn;
        assert!((now[0] - Vec3::new(10.0, up, 0.0)).norm() < 1e-9, "{now:?}");
        assert!((now[1] - Vec3::new(10.0, -up, 0.0)).norm() < 1e-9);
        let Some(ScalarBc::FixedValue(now)) = p.conditions.get(1) else {
            panic!("the pressure is held");
        };
        assert!((now[0] - (3.0 - 0.5 * up * up)).abs() < 1e-9, "{now:?}");
        // A lift that is not one yet cannot blow the stream away, nor a number that is none.
        for lift in [f64::NAN, 1.0e30, f64::INFINITY] {
            for _ in 0..50 {
                v.update(lift, &mut p, &mut u);
            }
        }
        assert!((v.circulation * turn - 2.0).abs() < 1e-9);
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
//! The force that keeps a periodic flow going.
//!
//! A flow whose sides are periodic has no inlet to say how much of it there is and no fall in
//! pressure from one side to the other: the pressure a real one loses in each period has to be put
//! in as a force, the same everywhere, `G` in m/s² (the fall per metre over the density). The case
//! gives the mean velocity it wants and `G` is found on the way: after each pressure correction
//! the velocity is moved to that mean, and `G` by the force it took to move it.
//!
//! It reads the `meanVelocityForce` entry of `constant/fvOptions` or `system/fvOptions` (`Ubar`,
//! and `relaxation` if any), over the whole mesh, and keeps the force in
//! `<time>/uniform/<entry>Properties`, as OpenFOAM does, so that a run can go on from it. The
//! pressure `p` the case holds is what is left without `G`: it is periodic, and the pressure lost
//! over a period of length `L` is `G L`.

use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, Entry, FoamFile, Value};
use vortia_fv::{FvGeometry, VectorMatrix};

use crate::case::{Case, read_dict};
use crate::error::{Result, SolverError};
use crate::ico::switch;
use crate::marching::write_state;

const KIND: &str = "meanVelocityForce";

/// How far from what was asked, over it, the mean velocity may be before it is put right for the
/// run to count as settled.
const SETTLED: f64 = 1.0e-4;

pub(crate) struct MeanFlow {
    /// The entry's name, which its file takes.
    name: String,
    /// The mean speed asked for, and which way.
    speed: f64,
    along: Vec3,
    relaxation: f64,
    /// `G`.
    force: f64,
    /// How far the last mean was from the one asked for, over it.
    off: f64,
}

/// The active entries of the case's `fvOptions`, wherever it is.
pub(crate) fn active_options(case: &Case) -> Result<Vec<(String, String, Dictionary)>> {
    let mut out = Vec::new();
    for dir in ["constant", "system"] {
        let path = case.dir.join(dir).join("fvOptions");
        if !(path.is_file() || path.with_extension("gz").is_file()) {
            continue;
        }
        for (key, entry) in read_dict(&path)?.entries() {
            if let Entry::Dict(d) = entry
                && switch(d, "active") != Some(false)
            {
                out.push((format!("{dir}/fvOptions"), key.to_owned(), d.clone()));
            }
        }
    }
    Ok(out)
}

/// Whether an entry of `fvOptions` is one [`MeanFlow`] reads.
pub(crate) fn is_mean_flow(d: &Dictionary) -> bool {
    d.word("type") == Some(KIND)
}

impl MeanFlow {
    /// The force of the case, going on from the one kept in `start`. `None` when it has none.
    pub(crate) fn read(case: &Case, start: &Path, fv: &FvGeometry) -> Result<Option<Self>> {
        let mut found = active_options(case)?
            .into_iter()
            .filter(|(_, _, d)| is_mean_flow(d));
        let Some((file, name, d)) = found.next() else {
            return Ok(None);
        };
        if fv.turns() {
            return Err(SolverError::Setup(
                "periodic sides that turn into each other cannot be used with a meanVelocityForce, whose push would have to turn with them".into(),
            ));
        }
        let bad = |what: &str| Err(SolverError::Setup(format!("{file}: {name}: {what}")));
        if found.next().is_some() {
            return bad("there is more than one meanVelocityForce");
        }
        // The older form keeps the settings in a dictionary of their own.
        let own = d.dict("meanVelocityForceCoeffs").unwrap_or(&d);
        let get = |key: &str| own.values(key).or_else(|| d.values(key));
        let word = |key: &str| own.word(key).or_else(|| d.word(key));
        if !matches!(word("selectionMode"), None | Some("all")) {
            return bad("only 'selectionMode all' is supported");
        }
        if let Some(fields) = get("fields")
            .and_then(|v| v.first())
            .and_then(Value::as_list)
            && !matches!(fields, [one] if one.as_word() == Some("U"))
        {
            return bad("fields must be (U)");
        }
        let numbers: Option<Vec<f64>> = get("Ubar")
            .and_then(|v| v.last())
            .and_then(Value::as_list)
            .and_then(|l| l.iter().map(Value::as_scalar).collect());
        let ubar = match numbers.as_deref() {
            Some(&[x, y, z]) => Vec3::new(x, y, z),
            _ => return bad("Ubar must be a vector, such as (1 0 0)"),
        };
        let speed = ubar.norm();
        if !(speed.is_finite() && speed > 0.0) {
            return bad("Ubar must not be zero");
        }
        let relaxation = own
            .scalar("relaxation")
            .or_else(|| d.scalar("relaxation"))
            .unwrap_or(1.0);
        if !(relaxation > 0.0 && relaxation <= 1.0) {
            return bad("relaxation must be above 0 and at most 1");
        }
        let force = FoamFile::open(start.join("uniform").join(format!("{name}Properties")))
            .ok()
            .and_then(|f| f.dictionary().ok())
            .and_then(|(_, d)| d.scalar("gradient"))
            .filter(|g| g.is_finite())
            .unwrap_or(0.0);
        Ok(Some(Self {
            name,
            speed,
            along: ubar / speed,
            relaxation,
            force,
            off: 1.0,
        }))
    }

    /// Puts the force in the momentum equation.
    pub(crate) fn push(&self, eqn: &mut VectorMatrix, fv: &FvGeometry) {
        let g = self.along * self.force;
        for (s, &v) in eqn.source.iter_mut().zip(fv.volumes()) {
            *s = *s + g * v;
        }
    }

    /// Moves `u` to the mean asked for, and the force by what that took: `r_a` is what a unit of
    /// force moves each cell's velocity by. In time, `rate` is what the time term takes of the
    /// velocity (one over the step, or near it): a push that lasts a step moves all the fluid
    /// alike, whatever the friction between its cells, so the force grows by that times what is
    /// missing. By `r_a`, which counts that friction as if the cells around stood still, it would
    /// grow too much where the cells are thin for the step, and swing further every time.
    pub(crate) fn correct(
        &mut self,
        fv: &FvGeometry,
        u: &mut [Vec3],
        r_a: &[f64],
        rate: Option<f64>,
        log: &mut dyn FnMut(&str),
    ) {
        let (mut volume, mut mean, mut moved) = (0.0, 0.0, 0.0);
        for ((&v, &u), &r) in fv.volumes().iter().zip(u.iter()).zip(r_a) {
            volume += v;
            mean += v * u.dot(self.along);
            moved += v * r;
        }
        if !(volume > 0.0 && moved > 0.0) {
            return;
        }
        let (mean, moved) = (mean / volume, moved / volume);
        let more = self.relaxation * (self.speed - mean) / moved;
        self.off = ((self.speed - mean) / self.speed).abs();
        for (u, &r) in u.iter_mut().zip(r_a) {
            *u = *u + self.along * (r * more);
        }
        self.force += rate.map_or(more, |rate| more * moved * rate);
        log(&format!(
            "Pressure gradient source: uncorrected Ubar = {mean:.6e}, pressure gradient = {:.6e}\n",
            self.force
        ));
    }

    /// `G`, in m/s².
    pub(crate) fn force(&self) -> f64 {
        self.force
    }

    /// Whether the flow keeps its mean without being moved.
    pub(crate) fn settled(&self) -> bool {
        self.off < SETTLED
    }

    /// Keeps the force beside the time `name`.
    pub(crate) fn write(&self, case: &Path, name: &str) -> Result<()> {
        let object = format!("{}Properties", self.name);
        let text = format!(
            "FoamFile\n{{\n    version 2.0;\n    format ascii;\n    class dictionary;\n    \
             location \"{name}/uniform\";\n    object {object};\n}}\n\ngradient {:e};\n",
            self.force
        );
        write_state(&case.join(name).join("uniform").join(object), &text)
    }
}

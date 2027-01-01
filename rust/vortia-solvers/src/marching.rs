//! Fields marched in time: what each step needs of the steps before it, and
//! how a run that is continued finds it again.
//!
//! `ddt … Euler` needs the value one step back; `backward` (second order)
//! also the one two steps back and the length of the step between them. The
//! first step of a case that starts with neither is an Euler step, as
//! OpenFOAM's is: one step of a lower order leaves the run second-order.
//! With `backward` a time directory keeps the value of the step before in
//! `<field>_0` and the step in `uniform/time`, under OpenFOAM's names, so a
//! continued run gives the same values as one that never stopped.

use std::ops::{Mul, Sub};
use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::{Data, ScalarField, VectorField};
use vortia_foamfile::{Dictionary, FoamFile};
use vortia_fv::TimeCoeffs;
use vortia_mesh::PolyMesh;

use crate::error::{Result, SolverError};
use crate::laplacian::Ddt;
use crate::scalar_transport::face_values;

/// The name OpenFOAM gives the value of `field` one step back.
pub(crate) fn old_name(field: &str) -> String {
    format!("{field}_0")
}

/// One field's past and the weights of the step under way.
#[derive(Debug, Clone)]
pub(crate) struct Marched<T> {
    scheme: Ddt,
    coeffs: TimeCoeffs,
    old: Vec<T>,
    older: Option<Vec<T>>,
    started: bool,
    delta_t: f64,
}

impl<T> Marched<T>
where
    T: Copy + Mul<f64, Output = T> + Sub<Output = T>,
{
    /// A field marched with `scheme`; `older` is its value a step before the
    /// start, when the run is continued.
    pub(crate) fn new(scheme: Ddt, older: Option<Vec<T>>) -> Self {
        Self {
            scheme,
            coeffs: TimeCoeffs {
                new: 0.0,
                old: 0.0,
                older: 0.0,
            },
            old: Vec::new(),
            older: older.filter(|_| scheme == Ddt::Backward),
            started: false,
            delta_t: 0.0,
        }
    }

    /// Starts a step of `dt` from the values `now`, after a step of `before`.
    pub(crate) fn begin(&mut self, now: &[T], dt: f64, before: Option<f64>) -> Result<()> {
        if self.started && self.scheme == Ddt::Backward {
            self.older = Some(std::mem::take(&mut self.old));
        }
        self.started = true;
        self.old = now.to_vec();
        self.delta_t = dt;
        self.coeffs = match (self.scheme, &self.older, before) {
            (Ddt::Steady, _, _) => {
                return Err(SolverError::Setup(
                    "a transient run needs a ddt scheme, not steadyState".into(),
                ));
            }
            (Ddt::Backward, Some(_), Some(before)) => TimeCoeffs::backward(dt, before)?,
            _ => TimeCoeffs::euler(dt)?,
        };
        Ok(())
    }

    pub(crate) fn coeffs(&self) -> TimeCoeffs {
        self.coeffs
    }

    /// The value one step back.
    pub(crate) fn old(&self) -> &[T] {
        &self.old
    }

    /// The value two steps back, when the step uses it.
    pub(crate) fn older(&self) -> Option<&[T]> {
        self.older.as_deref().filter(|_| self.coeffs.older != 0.0)
    }

    /// The value a step before the start of a run that goes on, until its first step.
    pub(crate) fn before_start(&self) -> Option<&[T]> {
        self.older.as_deref().filter(|_| !self.started)
    }

    /// Puts what `change` makes of each moment of the past in its place.
    pub(crate) fn change_all(&mut self, change: impl Fn(&[T]) -> Vec<T>) {
        self.old = change(&self.old);
        self.older = self.older.take().map(|v| change(&v));
    }

    /// Changes every value of the past.
    pub(crate) fn change(&mut self, change: impl Fn(T) -> T) {
        for v in self.old.iter_mut().chain(self.older.iter_mut().flatten()) {
            *v = change(*v);
        }
    }

    /// The known part of the derivative in every place.
    pub(crate) fn known(&self) -> Vec<T> {
        match self.older() {
            Some(older) => self
                .old
                .iter()
                .zip(older)
                .map(|(&o, &oo)| self.coeffs.known(o, Some(oo)))
                .collect(),
            None => self
                .old
                .iter()
                .map(|&o| self.coeffs.known(o, None))
                .collect(),
        }
    }

    /// The value one step back when a continued run will need it.
    pub(crate) fn to_keep(&self) -> Option<&[T]> {
        (self.scheme == Ddt::Backward && self.started).then_some(self.old.as_slice())
    }
}

/// `at + r (at − before)`, `r` the ratio of the step to come to the last one:
/// the straight line through the last two steps, one step on.
pub(crate) fn extrapolated(at: f64, before: f64, r: f64) -> f64 {
    at + (at - before) * r
}

/// As [`extrapolated`], for a vector.
pub(crate) fn extrapolated_vec(at: Vec3, before: Vec3, r: f64) -> Vec3 {
    at + (at - before) * r
}

fn present(dir: &Path, name: &str) -> bool {
    dir.join(name).is_file() || dir.join(format!("{name}.gz")).is_file()
}

/// The cells of `<field>_0` in `dir`, when it is there.
pub(crate) fn read_older(dir: &Path, field: &str, n_cells: usize) -> Result<Option<Vec<f64>>> {
    let name = old_name(field);
    if !present(dir, &name) {
        return Ok(None);
    }
    let f = ScalarField::read(dir.join(&name))?;
    match f.internal.expand(n_cells) {
        Some(v) => Ok(Some(v)),
        None => Err(SolverError::Setup(format!("{name} does not fit the mesh"))),
    }
}

/// As [`read_older`], for a vector field.
pub(crate) fn read_older_vec(dir: &Path, field: &str, n: usize) -> Result<Option<Vec<Vec3>>> {
    let name = old_name(field);
    if !present(dir, &name) {
        return Ok(None);
    }
    let f = VectorField::read(dir.join(&name))?;
    match f.internal.expand(n) {
        Some(v) => Ok(Some(v)),
        None => Err(SolverError::Setup(format!("{name} does not fit the mesh"))),
    }
}

/// `phi_0` on every face, when `dir` has it.
pub(crate) fn read_older_flux(dir: &Path, mesh: &PolyMesh) -> Result<Option<Vec<f64>>> {
    let name = old_name("phi");
    if !present(dir, &name) {
        return Ok(None);
    }
    face_values(mesh, &ScalarField::read(dir.join(&name))?).map(Some)
}

/// Writes `<field>_0` and `uniform/time` beside `field` in the time `name` when
/// the scheme needs them to go on. `at` is the time and the steps taken.
pub(crate) fn write_past(
    case: &Path,
    name: &str,
    field: &ScalarField,
    past: &Marched<f64>,
    at: (f64, u64),
) -> Result<()> {
    if let Some(old) = past.to_keep() {
        write_old(case, name, field, old)?;
        write_last_step(case, name, at, past.delta_t)?;
    }
    Ok(())
}

/// Writes `field` with the cells `old` as `<field>_0`.
pub(crate) fn write_old(case: &Path, name: &str, field: &ScalarField, old: &[f64]) -> Result<()> {
    let mut out = field.clone();
    out.name = old_name(&field.name);
    out.internal = Data::NonUniform(old.to_vec());
    Ok(out.write(case, name)?)
}

/// As [`write_old`], for a vector field.
pub(crate) fn write_old_vec(
    case: &Path,
    name: &str,
    field: &VectorField,
    old: &[Vec3],
) -> Result<()> {
    let mut out = field.clone();
    out.name = old_name(&field.name);
    out.internal = Data::NonUniform(old.to_vec());
    Ok(out.write(case, name)?)
}

/// Where a time directory keeps the step it was reached with.
const STATE_DIR: &str = "uniform";
const STATE_FILE: &str = "time";

/// The step the time in `dir` was reached with, when it says.
pub(crate) fn read_last_step(dir: &Path) -> Option<f64> {
    let file = FoamFile::open(dir.join(STATE_DIR).join(STATE_FILE)).ok()?;
    let (_, d): (_, Dictionary) = file.dictionary().ok()?;
    d.scalar("deltaT").filter(|v| *v > 0.0 && v.is_finite())
}

/// Writes `uniform/time` beside the fields of the time `name`: its value,
/// the steps taken in this run and the last step.
pub(crate) fn write_last_step(
    case: &Path,
    name: &str,
    (time, index): (f64, u64),
    delta_t: f64,
) -> Result<()> {
    let file = case.join(name).join(STATE_DIR).join(STATE_FILE);
    let text = format!(
        "FoamFile\n{{\n    version 2.0;\n    format ascii;\n    class dictionary;\n    \
         location \"{name}/uniform\";\n    object time;\n}}\n\n\
         value {time:e};\nname \"{name}\";\nindex {index};\ndeltaT {delta_t:e};\n"
    );
    write_state(&file, &text)
}

/// Writes `file`, in a time's `uniform` directory, unless a link would take
/// the write elsewhere.
pub(crate) fn write_state(file: &Path, text: &str) -> Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    let linked = |p: &Path| {
        p.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    };
    if linked(dir) || linked(file) {
        return Err(SolverError::Setup(format!(
            "{} is a link; the run's state is not written through it",
            file.display()
        )));
    }
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(file, text))
        .map_err(|e| SolverError::Setup(format!("cannot write {}: {e}", file.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_step_is_euler_and_the_next_are_second_order() {
        let mut m = Marched::new(Ddt::Backward, None);
        m.begin(&[1.0], 0.5, None).unwrap();
        assert_eq!(m.coeffs(), TimeCoeffs::euler(0.5).unwrap());
        assert_eq!(m.known(), [2.0]);
        m.begin(&[3.0], 0.5, Some(0.5)).unwrap();
        assert_eq!(m.older(), Some(&[1.0][..]));
        // (4 · 3 − 1) / (2 · 0.5)
        assert_eq!(m.known(), [11.0]);
    }

    #[test]
    fn a_continued_run_starts_with_its_past() {
        let mut m = Marched::new(Ddt::Backward, Some(vec![1.0]));
        m.begin(&[3.0], 0.5, Some(0.5)).unwrap();
        assert_eq!(m.known(), [11.0]);
        // Without the step between them the past cannot be used.
        let mut m = Marched::new(Ddt::Backward, Some(vec![1.0]));
        m.begin(&[3.0], 0.5, None).unwrap();
        assert_eq!(m.known(), [6.0]);
    }

    #[test]
    fn euler_ignores_the_older_value() {
        let mut m = Marched::new(Ddt::Euler, Some(vec![1.0]));
        m.begin(&[3.0], 0.5, Some(0.5)).unwrap();
        m.begin(&[4.0], 0.5, Some(0.5)).unwrap();
        assert_eq!((m.older(), m.to_keep()), (None, None));
        assert_eq!(m.known(), [8.0]);
    }

    #[test]
    fn the_last_step_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_last_step(&dir.path().join("0.1")), None);
        write_last_step(dir.path(), "0.1", (0.1, 7), 0.012345678901234567).unwrap();
        assert_eq!(
            read_last_step(&dir.path().join("0.1")),
            Some(0.012345678901234567)
        );
    }
}

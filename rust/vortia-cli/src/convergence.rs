//! `vortia convergence`: what a number got from several meshes says about its error, with the grid
//! convergence index of three meshes and a least-squares fit of four or more.

use std::io::Write as _;
use std::process::ExitCode;

use vortia_post::{Trend, gci, refinement};

use crate::{shown, usage_error};

/// Runs `convergence`; the arguments are `SIZE=VALUE`, one a mesh.
pub fn run(args: &[&str]) -> ExitCode {
    let mut meshes = Vec::new();
    for word in args {
        let pair = word.split_once('=').and_then(|(size, value)| {
            let read = |w: &str| w.trim().parse::<f64>().ok().filter(|v| v.is_finite());
            Some((read(size)?, read(value)?))
        });
        match pair {
            Some(p) => meshes.push(p),
            None => {
                return usage_error(&format!(
                    "a mesh is SIZE=VALUE with two numbers, not '{}'",
                    shown(word)
                ));
            }
        }
    }
    if meshes.len() < 3 {
        return usage_error("convergence needs three meshes or more, each as SIZE=VALUE");
    }
    meshes.sort_by(|a, b| a.0.total_cmp(&b.0));
    match report(&meshes) {
        Ok(text) => {
            out!("{text}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            fail!("{}", shown(&message));
            ExitCode::FAILURE
        }
    }
}

/// `amount`, also as a share of `value` when it has one.
fn with_share(amount: f64, value: f64) -> String {
    let share = 100.0 * amount / value.abs();
    if share.is_finite() {
        format!("{amount:.3e} ({share:.2} %)")
    } else {
        format!("{amount:.3e}")
    }
}

/// The report of `meshes`, finest first.
fn report(meshes: &[(f64, f64)]) -> Result<String, String> {
    if let [fine, middle, coarse] = *meshes {
        if fine.0 <= 0.0 {
            return Err("the size of the cells must be above zero".into());
        }
        let (r21, r32) = (middle.0 / fine.0, coarse.0 / middle.0);
        let g = gci(fine.1, middle.1, coarse.1, r21, r32, 1.25).map_err(|e| e.to_string())?;
        let index = if g.relative {
            g.fine * fine.1.abs()
        } else {
            g.fine
        };
        return Ok(format!(
            "Three meshes: grid convergence index (Celik et al., 2008)\n\
             \x20   finest value         {:.6e}\n\
             \x20   order of convergence {:.2}\n\
             \x20   for no cell size     {:.6e}\n\
             \x20   uncertainty          ± {}\n\
             \x20   asymptotic ratio     {:.3} (1 when the order holds on all three)",
            fine.1,
            g.observed_order,
            g.extrapolated,
            with_share(index, fine.1),
            g.asymptotic_ratio,
        ));
    }
    let r = refinement(meshes).map_err(|e| e.to_string())?;
    let value = r.finest.1;
    let limit = r.extrapolated.map_or_else(
        || "none: the values do not come together".to_owned(),
        |v| format!("{v:.6e}"),
    );
    let mut text = format!(
        "{} meshes: least-squares fit (Eça and Hoekstra, 2014)\n\
         \x20   finest value         {value:.6e}\n\
         \x20   order of convergence {:.2}\n\
         \x20   for no cell size     {limit}\n\
         \x20   uncertainty          ± {}\n\
         \x20   scatter              {} about the fit, {} from one mesh to the next",
        meshes.len(),
        r.observed_order,
        with_share(r.uncertainty, value),
        with_share(r.scatter, value),
        with_share(r.step, value),
    );
    let fixed = match r.trend {
        Trend::Observed | Trend::None => None,
        Trend::First => Some("order 1"),
        Trend::Second => Some("order 2"),
        Trend::FirstAndSecond => Some("orders 1 and 2 together"),
    };
    if let Some(fixed) = fixed {
        text.push_str(&format!(
            "\n  The order the values show is not one a scheme has: the limit is a fit with {fixed}."
        ));
    }
    if r.step > 0.0 && !r.regular() {
        text.push_str(
            "\n  The values do not converge regularly: the uncertainty is wide, and more or finer \
             meshes are needed to trust the limit.",
        );
    }
    Ok(text)
}

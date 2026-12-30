//! What a series of four meshes or more says about the error of a number: the least-squares
//! procedure of Eça and Hoekstra, "A procedure for the estimation of the numerical uncertainty of
//! CFD calculations based on grid refinement studies", J. Comput. Phys. 262 (2014) 104-130.
//!
//! The index of three meshes ([`crate::gci`]) trusts every value. On triangles each mesh is
//! arranged its own way and the values scatter about the curve they follow, so three of them may
//! give any order, or none. More meshes and a fit say how large that scatter is, and count it.

use crate::error::{PostError, Result};

/// How the values fall with the size `h` of the cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trend {
    /// `value + a h^p` with the order `p` the values show, between 0.5 and 2.1.
    Observed,
    /// The order the values show is not one the schemes can have, and a fixed one fits: `a h`.
    First,
    /// The same with `a h²`.
    Second,
    /// The same with `a h + b h²`.
    FirstAndSecond,
    /// The values do not come closer together as the cells shrink.
    None,
}

/// The error of the finest mesh's value, from every mesh of a series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Refinement {
    /// The size of the finest cells and the value they give.
    pub finest: (f64, f64),
    /// The order of convergence that fits the values best, believable or not.
    pub observed_order: f64,
    pub trend: Trend,
    /// The value for cells of no size, when the values go towards one.
    pub extrapolated: Option<f64>,
    /// The standard deviation of the values about the fitted curve.
    pub scatter: f64,
    /// The mean difference between one mesh and the next: a scatter above it hides the trend.
    pub step: f64,
    /// The uncertainty of the finest value, in its units: meant to hold the exact one in 95 of 100
    /// studies.
    pub uncertainty: f64,
}

impl Refinement {
    /// Whether the values follow their curve closely, at an order a scheme can have.
    pub fn regular(&self) -> bool {
        self.trend == Trend::Observed && self.scatter < self.step
    }
}

fn invalid<T>(text: &str) -> Result<T> {
    Err(PostError::Invalid(text.to_owned()))
}

/// One mesh: its weight in the fit, its size over the finest one's and its value.
type Mesh = (f64, f64, f64);

/// A fitted curve: its value for no size, its standard deviation and its value on the finest mesh.
#[derive(Clone, Copy)]
struct Fit {
    limit: f64,
    scatter: f64,
    finest: f64,
}

/// The curve `limit + a h^p + b h^q` closest to `meshes`, without `b` when `q` is not given.
/// `found` numbers of it come from the values themselves.
fn fit(meshes: &[Mesh], p: f64, q: Option<f64>, found: f64) -> Option<Fit> {
    let mean = |of: &dyn Fn(&Mesh) -> f64| meshes.iter().map(|m| m.0 * of(m)).sum::<f64>();
    let x = |m: &Mesh| m.1.powf(p);
    let y = |m: &Mesh| q.map_or(0.0, |q| m.1.powf(q));
    let (mx, my, mv) = (mean(&x), mean(&y), mean(&|m| m.2));
    let (dx, dy, dv) = (
        |m: &Mesh| x(m) - mx,
        |m: &Mesh| y(m) - my,
        |m: &Mesh| m.2 - mv,
    );
    let (xx, xv) = (mean(&|m| dx(m) * dx(m)), mean(&|m| dx(m) * dv(m)));
    let (a, b) = if q.is_some() {
        let (xy, yy) = (mean(&|m| dx(m) * dy(m)), mean(&|m| dy(m) * dy(m)));
        let yv = mean(&|m| dy(m) * dv(m));
        let det = xx * yy - xy * xy;
        ((xv * yy - yv * xy) / det, (yv * xx - xv * xy) / det)
    } else {
        (xv / xx, 0.0)
    };
    let limit = mv - a * mx - b * my;
    let rest = mean(&|m| (dv(m) - a * dx(m) - b * dy(m)).powi(2)).max(0.0);
    let n = meshes.len() as f64;
    let scatter = (n * rest / (n - found)).sqrt();
    let finest = limit + a + b;
    [limit, scatter, finest]
        .iter()
        .all(|v| v.is_finite())
        .then_some(Fit {
            limit,
            scatter,
            finest,
        })
}

/// The order that fits `meshes` best and its curve.
fn free_order(meshes: &[Mesh]) -> Option<(f64, Fit)> {
    let better = |best: Option<(f64, Fit)>, p: f64| match (best, fit(meshes, p, None, 3.0)) {
        (Some(b), Some(f)) if b.1.scatter <= f.scatter => Some(b),
        (_, Some(f)) => Some((p, f)),
        (b, None) => b,
    };
    // An offset keeps the search off 0, where the curve is flat.
    let coarse = (-160..160).map(|k| f64::from(k) * 0.05 + 0.0251);
    let (near, _) = coarse.fold(None, better)?;
    (-250..=250)
        .map(|k| near + f64::from(k) * 1.0003e-4)
        .fold(None, better)
}

/// The error of the finest of `meshes`, each the size of its cells and the value it gives.
///
/// The sizes only count through their ratios: the edge of a cell, or the count of cells to the
/// power −1/2 in two dimensions and −1/3 in three. Four different ones are the least.
pub fn refinement(meshes: &[(f64, f64)]) -> Result<Refinement> {
    if meshes.iter().any(|m| !(m.0.is_finite() && m.1.is_finite())) {
        return invalid("all inputs must be finite");
    }
    if meshes.iter().any(|m| m.0 <= 0.0) {
        return invalid("the size of the cells must be above zero");
    }
    let mut sorted = meshes.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let distinct = sorted
        .windows(2)
        .all(|w| matches!(w, [a, b] if b.0 > a.0 * (1.0 + 1e-9)));
    let (4.., true, Some(&finest)) = (sorted.len(), distinct, sorted.first()) else {
        return invalid("a fit needs four meshes or more, each of its own size");
    };
    let n = sorted.len() as f64;
    let (low, high) = sorted
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), m| {
            (l.min(m.1), h.max(m.1))
        });
    let step = (high - low) / (n - 1.0);
    if step == 0.0 {
        return Ok(Refinement {
            finest,
            observed_order: 0.0,
            trend: Trend::None,
            extrapolated: Some(finest.1),
            scatter: 0.0,
            step,
            uncertainty: 0.0,
        });
    }

    let share: f64 = sorted.iter().map(|m| finest.0 / m.0).sum();
    let even: Vec<Mesh> = sorted
        .iter()
        .map(|m| (1.0 / n, m.0 / finest.0, m.1))
        .collect();
    let to_the_fine: Vec<Mesh> = sorted
        .iter()
        .map(|m| (finest.0 / m.0 / share, m.0 / finest.0, m.1))
        .collect();
    let chosen = [&even, &to_the_fine]
        .into_iter()
        .filter_map(|m| free_order(m).map(|(p, f)| (m, p, f)))
        .min_by(|a, b| a.2.scatter.total_cmp(&b.2.scatter));
    let Some((weighted, order, free)) = chosen else {
        return invalid("no curve fits these values");
    };
    let first = (Trend::First, fit(weighted, 1.0, None, 2.0));
    let second = (Trend::Second, fit(weighted, 2.0, None, 2.0));
    let both = (Trend::FirstAndSecond, fit(weighted, 1.0, Some(2.0), 3.0));
    let candidates = if order <= 0.0 {
        vec![]
    } else if order < 0.5 {
        vec![first, second, both]
    } else if order < 2.1 {
        vec![(Trend::Observed, Some(free))]
    } else {
        vec![second, both]
    };
    let best = candidates
        .into_iter()
        .filter_map(|(t, f)| f.map(|f| (t, f)))
        .min_by(|a, b| a.1.scatter.total_cmp(&b.1.scatter));
    let Some((trend, curve)) = best else {
        return Ok(Refinement {
            finest,
            observed_order: order,
            trend: Trend::None,
            extrapolated: None,
            scatter: free.scatter,
            step,
            uncertainty: 3.0 * (high - low),
        });
    };
    let error = (finest.1 - curve.limit).abs();
    let off = (finest.1 - curve.finest).abs();
    let uncertainty = if curve.scatter < step {
        let safety = if trend == Trend::Observed { 1.25 } else { 3.0 };
        safety * error + curve.scatter + off
    } else {
        3.0 * curve.scatter / step * (error + curve.scatter + off)
    };
    if !uncertainty.is_finite() {
        return invalid("no curve fits these values");
    }
    Ok(Refinement {
        finest,
        observed_order: order,
        trend,
        extrapolated: Some(curve.limit),
        scatter: curve.scatter,
        step,
        uncertainty,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [f64; 6] = [8.0, 5.657, 4.0, 2.828, 2.0, 1.414];

    #[test]
    fn values_on_a_curve_give_its_order_and_its_limit() {
        for order in [0.6, 1.0, 1.5, 2.0] {
            let meshes = SIZES.map(|h| (h, 3.0 - 0.02 * h.powf(order)));
            let r = refinement(&meshes).unwrap();
            assert!((r.observed_order - order).abs() < 1e-3, "{r:?}");
            assert!((r.extrapolated.unwrap() - 3.0).abs() < 1e-4, "{r:?}");
            assert!(r.regular() && r.scatter < 1e-4, "{r:?}");
            let error = 0.02 * 1.414_f64.powf(order);
            assert!((r.uncertainty / error - 1.25).abs() < 0.02, "{r:?}");
            // Neither the order of the meshes nor the unit of their sizes matters.
            let mut other = meshes.map(|(h, v)| (h * 1e-3, v));
            other.reverse();
            let o = refinement(&other).unwrap();
            assert!((o.uncertainty / r.uncertainty - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn values_that_scatter_are_doubted_more() {
        let noise = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0];
        let study = |size: f64| {
            let meshes: Vec<_> = SIZES
                .iter()
                .zip(noise)
                .map(|(&h, n)| (h, 1.0 + 0.01 * h + size * n))
                .collect();
            refinement(&meshes).unwrap()
        };
        let (clean, some, lost) = (study(0.0), study(0.002), study(0.05));
        assert!(clean.uncertainty < some.uncertainty && some.uncertainty < lost.uncertainty);
        assert!(clean.regular() && !lost.regular(), "{lost:?}");
        assert!(lost.scatter > lost.step);
        // The uncertainty holds the exact value in all three.
        for r in [clean, some, lost] {
            assert!((r.finest.1 - 1.0).abs() <= r.uncertainty, "{r:?}");
        }
    }

    #[test]
    fn an_order_no_scheme_has_is_not_believed() {
        let steep = refinement(&SIZES.map(|h| (h, 1.0 + 1e-3 * h.powi(4)))).unwrap();
        assert!(steep.observed_order > 3.9, "{steep:?}");
        assert!(matches!(steep.trend, Trend::Second | Trend::FirstAndSecond));
        let away = refinement(&SIZES.map(|h| (h, 1.0 / h))).unwrap();
        assert_eq!((away.trend, away.extrapolated), (Trend::None, None));
        assert!(away.uncertainty > 1.0, "{away:?}");
    }

    #[test]
    fn what_is_not_a_series_of_meshes_is_refused() {
        let bad: [&[(f64, f64)]; 6] = [
            &[],
            &[(1.0, 1.0), (2.0, 1.1), (4.0, 1.3)],
            &[(1.0, 1.0), (2.0, 1.1), (2.0, 1.1), (4.0, 1.3)],
            &[(0.0, 1.0), (2.0, 1.1), (3.0, 1.1), (4.0, 1.3)],
            &[(-1.0, 1.0), (2.0, 1.1), (3.0, 1.1), (4.0, 1.3)],
            &[(1.0, f64::NAN), (2.0, 1.1), (3.0, 1.1), (4.0, 1.3)],
        ];
        for meshes in bad {
            assert!(refinement(meshes).is_err(), "{meshes:?}");
        }
        let same = refinement(&SIZES.map(|h| (h, 2.0))).unwrap();
        assert_eq!((same.uncertainty, same.extrapolated), (0.0, Some(2.0)));
        for huge in [1e300, 1e-300] {
            let r = refinement(&SIZES.map(|h| (h * huge, huge * h)));
            assert!(r.is_err() || r.unwrap().uncertainty.is_finite());
        }
    }
}

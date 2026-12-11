// SPDX-License-Identifier: GPL-3.0-or-later
//! A drawn outline pulled straight into a solid.
//!
//! The outline is a [`Region`] (an outer loop and any holes, every line named). The mesher cuts it
//! into triangles, and each triangle is stacked into layers of prisms along z, three tetrahedra to
//! a prism. The split of every prism follows the rule "the diagonal of a side face runs from the
//! lower-numbered footprint vertex at the bottom to the higher one at the top", so neighbouring
//! prisms agree on their shared faces and the mesh is conforming.
//!
//! The skin of the solid is named: every outline line is a side patch, and the two ends are
//! [`BOTTOM`] (z = 0) and [`TOP`] (z = depth). Supports and loads attach to those names.
//! The result is a [`SolidSolution`], the same the block solver returns.

use std::collections::HashMap;

use vortia_mesh::tri2d::{self, Extrusion, Options, Region};

use crate::Error;
use crate::elasticity::Material;
use crate::solid::{
    Conditions, GRAVITY, Load, Order, SolidSolution, Support, assemble, boundary_triangles,
};

/// The patch at z = 0.
pub const BOTTOM: &str = "@bottom";
/// The patch at z = depth.
pub const TOP: &str = "@top";
/// The most tetrahedra a solid may have.
pub const MAX_TETS: usize = 300_000;
/// The most layers along the depth.
pub const MAX_LAYERS: usize = 60;

/// A drawn outline, its depth, its material, and what holds and loads it.
#[derive(Clone, Debug, PartialEq)]
pub struct PrismModel {
    /// The outline in metres: the first loop is the outside, the others are holes.
    pub region: Region,
    /// The size of the triangles in the plane, in metres.
    pub size: f64,
    /// The extent along z in metres.
    pub depth: f64,
    /// The layers of prisms along z.
    pub layers: usize,
    pub material: Material,
    /// A support per patch name; a name not listed is free.
    pub supports: Vec<(String, Support)>,
    /// A load per patch name.
    pub loads: Vec<(String, Load)>,
    /// Whether the body's own weight acts (along -z).
    pub gravity: bool,
}

/// The names of the patches the solid has: the outline's lines in order of first appearance, then
/// [`BOTTOM`] and [`TOP`].
pub fn patch_names(region: &Region) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for segment in region.loops.iter().flatten() {
        if !names.contains(&segment.patch) {
            names.push(segment.patch.clone());
        }
    }
    names.push(BOTTOM.to_string());
    names.push(TOP.to_string());
    names
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn validate(model: &PrismModel) -> Result<(), Error> {
    let bad = |m: &str| Err(Error::Invalid(m.to_string()));
    if !(model.size.is_finite() && model.size > 0.0) {
        return bad("The mesh size must be positive");
    }
    if !(model.depth.is_finite() && model.depth > 0.0) {
        return bad("The depth must be positive");
    }
    if model.layers == 0 || model.layers > MAX_LAYERS {
        return Err(Error::Invalid(format!(
            "The solid needs between 1 and {MAX_LAYERS} layers along its depth"
        )));
    }
    let m = &model.material;
    if !(m.young.is_finite() && m.young > 0.0) {
        return bad("Young's modulus must be positive");
    }
    if !(m.poisson.is_finite() && m.poisson > -1.0 && m.poisson < 0.5) {
        return bad("Poisson's ratio must be between -1 and 0.5");
    }
    if !(m.density.is_finite() && m.density >= 0.0) {
        return bad("The density cannot be negative");
    }
    for (_, load) in &model.loads {
        let ok = match load {
            Load::Traction(t) => t.iter().all(|v| v.is_finite()),
            Load::Pressure(p) => p.is_finite(),
        };
        if !ok {
            return bad("A load is not a finite number");
        }
    }
    if model.supports.is_empty() {
        return Err(Error::Singular(
            "The solid is not held: give at least one patch a support".into(),
        ));
    }
    let known = patch_names(&model.region);
    for (name, _) in model.supports.iter().map(|(n, s)| (n, s)) {
        if !known.contains(name) {
            return Err(Error::Invalid(format!("There is no patch called '{name}'")));
        }
    }
    for (name, _) in &model.loads {
        if !known.contains(name) {
            return Err(Error::Invalid(format!("There is no patch called '{name}'")));
        }
    }
    Ok(())
}

/// Solves the model with linear elements.
pub fn solve_prism(model: &PrismModel) -> Result<SolidSolution, Error> {
    solve_prism_with(model, Order::Linear)
}

/// Solves the model with elements of the given order.
pub fn solve_prism_with(model: &PrismModel, order: Order) -> Result<SolidSolution, Error> {
    validate(model)?;
    let plane = tri2d::triangulate(
        &model.region,
        &Options::new(model.size, Extrusion::Planar { thickness: 1.0 }),
    )?;
    let per_layer = plane.points.len();
    let layers = model.layers;
    let tets_count = plane
        .triangles
        .len()
        .saturating_mul(3)
        .saturating_mul(layers);
    let most = order.max_tets().min(MAX_TETS);
    if tets_count > most {
        return Err(Error::Invalid(format!(
            "The solid would have {tets_count} tetrahedra; the most is {most}: make the mesh size larger or use fewer layers"
        )));
    }
    let mut nodes = Vec::with_capacity(per_layer * (layers + 1));
    for k in 0..=layers {
        let z = model.depth * k as f64 / layers as f64;
        nodes.extend(plane.points.iter().map(|p| [p[0], p[1], z]));
    }
    let at = |v: usize, k: usize| v + per_layer * k;
    let mut tets = Vec::with_capacity(tets_count);
    for tri in &plane.triangles {
        let mut v = *tri;
        v.sort_unstable();
        let [a, b, c] = v;
        for k in 0..layers {
            let (a0, b0, c0) = (at(a, k), at(b, k), at(c, k));
            let (a1, b1, c1) = (at(a, k + 1), at(b, k + 1), at(c, k + 1));
            tets.push([a0, b0, c0, c1]);
            tets.push([a0, b0, b1, c1]);
            tets.push([a0, a1, b1, c1]);
        }
    }

    // Name the skin: which patch each boundary triangle is on.
    let mut line_of: HashMap<(usize, usize), usize> = HashMap::new();
    for &(a, b, patch) in &plane.edges {
        line_of.insert((a.min(b), a.max(b)), patch);
    }
    let names: Vec<String> = plane
        .patches
        .iter()
        .cloned()
        .chain([BOTTOM.to_string(), TOP.to_string()])
        .collect();
    let bottom = plane.patches.len();
    let top = bottom + 1;
    let skin = boundary_triangles(&tets);
    let mut owner: Vec<Option<usize>> = Vec::with_capacity(skin.len());
    for tri in &skin {
        let layer = |nd: usize| nd / per_layer;
        let foot = |nd: usize| nd % per_layer;
        if tri.iter().all(|&nd| layer(nd) == 0) {
            owner.push(Some(bottom));
        } else if tri.iter().all(|&nd| layer(nd) == layers) {
            owner.push(Some(top));
        } else {
            let mut feet: Vec<usize> = tri.iter().map(|&nd| foot(nd)).collect();
            feet.sort_unstable();
            feet.dedup();
            let patch = match feet.as_slice() {
                [p, q] => line_of.get(&(*p, *q)).copied(),
                _ => None,
            };
            owner.push(patch);
        }
    }
    if owner.iter().any(|o| o.is_none()) {
        return Err(Error::Mesh(
            "The skin of the solid has a face that belongs to no line".into(),
        ));
    }

    let n = nodes.len();
    let mut fixed = vec![false; 3 * n];
    let mut held: Vec<([usize; 3], [bool; 3])> = Vec::new();
    for (name, support) in &model.supports {
        let Some(patch) = names.iter().position(|p| p == name) else {
            continue;
        };
        let axis = roller_axis(patch, bottom, top, &nodes, &skin, &owner)?;
        for (tri, _) in skin.iter().zip(&owner).filter(|(_, o)| **o == Some(patch)) {
            let mut flags = [false; 3];
            match (support, axis) {
                (Support::Fixed, _) => flags = [true; 3],
                (Support::Roller, Some(axis)) => flags[axis] = true,
                _ => {}
            }
            held.push((*tri, flags));
            for &nd in tri {
                match support {
                    Support::Fixed => (0..3).for_each(|c| fixed[3 * nd + c] = true),
                    Support::Roller => match axis {
                        Some(axis) => fixed[3 * nd + axis] = true,
                        None => {
                            return Err(Error::Invalid(format!(
                                "A roller needs a flat patch parallel to an axis; '{name}' is not"
                            )));
                        }
                    },
                }
            }
        }
    }

    let mut apex: HashMap<[usize; 3], usize> = HashMap::new();
    if model
        .loads
        .iter()
        .any(|(_, l)| matches!(l, Load::Pressure(_)))
    {
        let wanted: std::collections::HashSet<[usize; 3]> = skin
            .iter()
            .map(|t| {
                let mut k = *t;
                k.sort_unstable();
                k
            })
            .collect();
        for t in &tets {
            for skip in 0..4 {
                let mut k = [0usize; 3];
                let mut at = 0;
                for (i, &nd) in t.iter().enumerate() {
                    if i != skip {
                        k[at] = nd;
                        at += 1;
                    }
                }
                k.sort_unstable();
                if wanted.contains(&k) {
                    apex.insert(k, t[skip]);
                }
            }
        }
    }
    let mut tractions: Vec<([usize; 3], [f64; 3])> = Vec::new();
    for (name, load) in &model.loads {
        let Some(patch) = names.iter().position(|p| p == name) else {
            continue;
        };
        for (tri, _) in skin.iter().zip(&owner).filter(|(_, o)| **o == Some(patch)) {
            let traction = match load {
                Load::Traction(t) => *t,
                Load::Pressure(p) => {
                    let normal = outward(tri, &apex, &nodes);
                    normal.map(|c| -p * c)
                }
            };
            tractions.push((*tri, traction));
        }
    }
    let mut solution = assemble(
        order,
        nodes,
        tets,
        &model.material,
        Conditions {
            fixed,
            held,
            tractions,
            gravity: if model.gravity {
                [0.0, 0.0, -GRAVITY]
            } else {
                [0.0; 3]
            },
        },
    )?;
    solution.skin = skin
        .iter()
        .zip(&owner)
        .filter_map(|(tri, o)| Some((*tri, (*o)?)))
        .collect();
    solution.patches = names;
    Ok(solution)
}

/// The axis a roller on the patch holds: z for the ends, the horizontal normal for a straight
/// side parallel to x or y, none otherwise.
fn roller_axis(
    patch: usize,
    bottom: usize,
    top: usize,
    nodes: &[[f64; 3]],
    skin: &[[usize; 3]],
    owner: &[Option<usize>],
) -> Result<Option<usize>, Error> {
    if patch == bottom || patch == top {
        return Ok(Some(2));
    }
    let mut normal: Option<[f64; 3]> = None;
    for (tri, _) in skin.iter().zip(owner).filter(|(_, o)| **o == Some(patch)) {
        let (Some(&p0), Some(&p1), Some(&p2)) =
            (nodes.get(tri[0]), nodes.get(tri[1]), nodes.get(tri[2]))
        else {
            continue;
        };
        let n = cross(sub(p1, p0), sub(p2, p0));
        let len = dot(n, n).sqrt();
        if len <= 0.0 {
            continue;
        }
        let n = n.map(|c| c / len);
        match normal {
            None => normal = Some(n),
            Some(m) if (dot(m, n).abs() - 1.0).abs() > 1e-6 => return Ok(None),
            _ => {}
        }
    }
    Ok(normal.and_then(|n| {
        let axis = (0..2).find(|&c| n[c].abs() > 1.0 - 1e-6)?;
        Some(axis)
    }))
}

/// The unit normal of a skin triangle, pointing out of the solid. `apex` maps a sorted triangle to
/// the fourth corner of the tetrahedron that owns it, which lies on the inside.
fn outward(tri: &[usize; 3], apex: &HashMap<[usize; 3], usize>, nodes: &[[f64; 3]]) -> [f64; 3] {
    let (Some(&p0), Some(&p1), Some(&p2)) =
        (nodes.get(tri[0]), nodes.get(tri[1]), nodes.get(tri[2]))
    else {
        return [0.0; 3];
    };
    let n = cross(sub(p1, p0), sub(p2, p0));
    let len = dot(n, n).sqrt();
    if len <= 0.0 {
        return [0.0; 3];
    }
    let n = n.map(|c| c / len);
    let mut key = *tri;
    key.sort_unstable();
    let Some(&q) = apex.get(&key).and_then(|&nd| nodes.get(nd)) else {
        return n;
    };
    if dot(n, sub(q, p0)) > 0.0 {
        n.map(|c| -c)
    } else {
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    fn model(region: Region) -> PrismModel {
        PrismModel {
            region,
            size: 0.05,
            depth: 0.1,
            layers: 2,
            material: Material::STEEL,
            supports: Vec::new(),
            loads: Vec::new(),
            gravity: false,
        }
    }

    fn bar() -> PrismModel {
        let mut m = model(Region {
            loops: vec![shapes::rectangle(
                0.0,
                0.0,
                1.0,
                0.1,
                ["bottom", "right", "top", "left"],
            )],
        });
        m.supports = vec![
            ("left".into(), Support::Roller),
            ("bottom".into(), Support::Roller),
            (BOTTOM.into(), Support::Roller),
        ];
        m.loads = vec![("right".into(), Load::Traction([100e6, 0.0, 0.0]))];
        m
    }

    #[test]
    fn an_extruded_bar_matches_the_uniaxial_closed_form() {
        let sol = solve_prism(&bar()).expect("solves");
        let area = 0.1 * 0.1;
        assert!(
            (sol.volume - 1.0 * area).abs() < 1e-9,
            "volume {}",
            sol.volume
        );
        let sx = sol.stress.iter().map(|s| s[0]).sum::<f64>() / sol.stress.len() as f64;
        assert!((sx - 100e6).abs() / 100e6 < 1e-6, "σx {sx}");
        let delta = 100e6 * 1.0 / Material::STEEL.young;
        let tip = sol.displacement.iter().map(|d| d[0]).fold(0.0, f64::max);
        assert!((tip - delta).abs() / delta < 1e-6, "tip {tip}");
        assert!((sol.reactions[0] + 100e6 * area).abs() / (100e6 * area) < 1e-6);
    }

    #[test]
    fn quadratic_elements_hold_the_same_bar_exactly() {
        // Three rollers hold the bar and a traction pulls it: the middle nodes of the held edges
        // are held with their corners, or the bar would not stay uniform.
        let mut m = bar();
        m.size = 0.1;
        let sol = solve_prism_with(&m, Order::Quadratic).expect("solves");
        let area = 0.1 * 0.1;
        let delta = 100e6 * 1.0 / Material::STEEL.young;
        let tip = sol.displacement.iter().map(|d| d[0]).fold(0.0, f64::max);
        assert!((tip - delta).abs() / delta < 1e-6, "tip {tip}");
        let sx = sol.stress.iter().map(|s| s[0]).sum::<f64>() / sol.stress.len() as f64;
        assert!((sx - 100e6).abs() / 100e6 < 1e-6, "σx {sx}");
        assert!((sol.reactions[0] + 100e6 * area).abs() / (100e6 * area) < 1e-6);
    }

    #[test]
    fn a_hole_removes_its_volume_and_pressure_balances() {
        let mut m = model(Region {
            loops: vec![
                shapes::rectangle(0.0, 0.0, 0.4, 0.3, ["bottom", "right", "top", "left"]),
                shapes::circle(0.2, 0.15, 0.06, "hole", 48, true),
            ],
        });
        m.size = 0.02;
        m.supports = vec![("left".into(), Support::Fixed)];
        m.loads = vec![
            ("hole".into(), Load::Pressure(1e6)),
            (TOP.into(), Load::Pressure(2e5)),
        ];
        let sol = solve_prism(&m).expect("solves");
        let exact = (0.4 * 0.3 - std::f64::consts::PI * 0.06 * 0.06) * 0.1;
        assert!(
            (sol.volume - exact).abs() / exact < 5e-3,
            "volume {}",
            sol.volume
        );
        // The supports carry exactly what the loads put on the body.
        for c in 0..3 {
            let scale = sol.applied.iter().map(|v| v.abs()).fold(1.0, f64::max);
            assert!(
                (sol.reactions[c] + sol.applied[c]).abs() / scale < 1e-6,
                "axis {c}: {:?} vs {:?}",
                sol.reactions,
                sol.applied
            );
        }
        // The top pressure pushes down: -z, magnitude p·area.
        assert!(sol.applied[2] < 0.0);
        // The skin is named: every patch has triangles, and the ends are flat at their z.
        assert_eq!(sol.patches, patch_names(&m.region));
        for k in 0..sol.patches.len() {
            assert!(sol.skin.iter().any(|(_, p)| *p == k), "patch {k} is empty");
        }
        let top = sol.patches.len() - 1;
        for (tri, _) in sol.skin.iter().filter(|(_, p)| *p == top) {
            assert!(tri.iter().all(|&i| (sol.nodes[i][2] - 0.1).abs() < 1e-12));
        }
    }

    #[test]
    fn unknown_patches_and_missing_supports_are_refused() {
        let mut m = bar();
        m.loads = vec![("nope".into(), Load::Pressure(1.0))];
        assert!(matches!(solve_prism(&m), Err(Error::Invalid(_))));
        let mut m = bar();
        m.supports.clear();
        assert!(matches!(solve_prism(&m), Err(Error::Singular(_))));
    }

    #[test]
    fn a_roller_on_a_curved_patch_is_refused() {
        let mut m = bar();
        m.region = Region {
            loops: vec![
                shapes::rectangle(0.0, 0.0, 0.4, 0.3, ["bottom", "right", "top", "left"]),
                shapes::circle(0.2, 0.15, 0.06, "hole", 48, true),
            ],
        };
        m.supports = vec![
            ("left".into(), Support::Fixed),
            ("hole".into(), Support::Roller),
        ];
        m.loads = vec![];
        assert!(matches!(solve_prism(&m), Err(Error::Invalid(_))));
    }
}

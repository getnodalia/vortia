//! Periodic sides that turn into each other: half a ring made of three equal passages. A field
//! that repeats from passage to passage must give every operator the same answer, turned, in the
//! passages whose sides are inside the mesh and in those that reach across the period.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::f64::consts::PI;

use vortia_core::{Aabb, Vec3};
use vortia_foamfile::{Dictionary, Entry, RawPolyMesh, Value};
use vortia_fv::fvgeom::{Turns, transform};
use vortia_fv::limited::{self, GradScheme};
use vortia_fv::ops::{self, Interpolation, SnGrad};
use vortia_fv::stress::{self, Tensor};
use vortia_fv::vector::{FaceScheme, dot_interpolate_with};
use vortia_fv::{
    Controls, FvGeometry, VectorBc, VectorBoundary, VectorMatrix, correction, pbicgstab_dilu,
};
use vortia_mesh::blocks::structured_box_raw;
use vortia_mesh::{PolyMesh, wall};

/// Cells across the ring, along a passage and in height.
const N: [usize; 3] = [5, 4, 2];
const PASSAGES: usize = 3;

fn about_z(angle: f64) -> Tensor {
    let (s, c) = angle.sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

fn word(w: &str) -> Entry {
    Entry::Values(vec![Value::Word(w.into())])
}

/// Makes a side one that turns about z into the side `other`.
fn turning(raw: &mut RawPolyMesh, name: &str, other: &str) {
    let vector = |v: [f64; 3]| Entry::Values(vec![Value::List(v.map(Value::Scalar).to_vec())]);
    let p = raw.patches.iter_mut().find(|p| p.name == name).unwrap();
    p.kind = "cyclic".into();
    p.dict = Dictionary::default();
    p.dict.set("neighbourPatch", word(other));
    p.dict.set("transform", word("rotational"));
    p.dict.set("rotationAxis", vector([0.0, 0.0, 2.0]));
    p.dict.set("rotationCentre", vector([0.0, 0.0, 0.7]));
}

/// The half ring, with leaning and uneven cells that repeat every sixth of a turn.
fn joined() -> (PolyMesh, FvGeometry) {
    joined_from(0)
}

/// The same with the half ring starting at another passage.
fn joined_from(passage: usize) -> (PolyMesh, FvGeometry) {
    let bounds = Aabb {
        min: Vec3::new(1.0, 0.0, 0.0),
        max: Vec3::new(2.0, PI, 0.5),
    };
    let mut raw = structured_box_raw(bounds, [N[0], N[1] * PASSAGES, N[2]]).unwrap();
    for p in &mut raw.points {
        let (r, a) = (p.x, p.y);
        let bump = (r - 1.0) * (2.0 - r);
        let radius = r + 0.3 * bump * (6.0 * a + p.z).sin();
        let angle = passage as f64 * PI / 3.0
            + a
            + 0.3 * (r - 1.0)
            + 0.1 * bump * (6.0 * a + 2.0 * r).cos();
        *p = Vec3::new(radius * angle.cos(), radius * angle.sin(), p.z + 0.1 * bump);
    }
    turning(&mut raw, "yMin", "yMax");
    turning(&mut raw, "yMax", "yMin");
    let inner = raw.patches.iter_mut().find(|p| p.name == "xMin");
    inner.unwrap().kind = "wall".into();
    let mesh = PolyMesh::from_raw(raw).unwrap().join_periodic().unwrap();
    let fv = FvGeometry::new(&mesh);
    (mesh, fv)
}

/// A number for each cell of a passage, the same every time.
fn number(cell: usize, k: usize) -> f64 {
    ((cell * 7 + k * 131 + 3) as f64 * 12.9898).sin() * 2.0
}

/// The passage a cell is in, and its place in it.
fn place(c: usize) -> (usize, usize) {
    let along = N[1] * PASSAGES;
    let (i, j, k) = (c % N[0], c / N[0] % along, c / (N[0] * along));
    (j / N[1], i + N[0] * (j % N[1] + N[1] * k))
}

fn vectors(mesh: &PolyMesh) -> Vec<Vec3> {
    vectors_from(0, mesh)
}

fn vectors_from(first: usize, mesh: &PolyMesh) -> Vec<Vec3> {
    (0..mesh.n_cells())
        .map(|c| {
            let (passage, at) = place(c);
            let v = Vec3::new(number(at, 0), number(at, 1), number(at, 2));
            transform(&about_z((first + passage) as f64 * PI / 3.0), v)
        })
        .collect()
}

fn scalars(mesh: &PolyMesh) -> Vec<f64> {
    (0..mesh.n_cells()).map(|c| number(place(c).1, 3)).collect()
}

/// The largest difference between what a cell has and what the middle passage has there, turned.
fn uneven<T: Turns + Default>(of: &[T], size: impl Fn(T) -> f64) -> f64 {
    let mut middle = vec![T::default(); of.len()];
    for (c, &x) in of.iter().enumerate() {
        if let (1, at) = place(c) {
            middle[at] = x;
        }
    }
    let largest = of.iter().map(|&x| size(x)).fold(0.0, f64::max);
    assert!(largest > 1e-3, "nothing to compare");
    let worst = of.iter().enumerate().map(|(c, &x)| {
        let (passage, at) = place(c);
        let turn = about_z((passage as f64 - 1.0) * PI / 3.0);
        size(x.plus(T::default(), middle[at].turned(&turn), 1.0))
    });
    worst.fold(0.0, f64::max) / largest
}

fn norm(t: Tensor) -> f64 {
    t.iter().flatten().map(|x| x * x).sum::<f64>().sqrt()
}

fn boundary(mesh: &PolyMesh) -> VectorBoundary {
    let conditions = mesh.patches().iter().map(|p| match p.name.as_str() {
        "xMin" => VectorBc::FixedValue(vec![Vec3::default(); p.size]),
        _ => VectorBc::ZeroGradient,
    });
    VectorBoundary {
        conditions: conditions.collect(),
        assignable: vec![false; mesh.patches().len()],
        turning: Vec::new(),
    }
}

/// A flux that repeats too, with some of it through the faces across the period.
fn flux(mesh: &PolyMesh, fv: &FvGeometry, bc: &VectorBoundary, u: &[Vec3]) -> Vec<f64> {
    let edge = bc.face_values(mesh, u);
    dot_interpolate_with(FaceScheme::SkewCorrected, mesh, fv, u, &edge)
}

/// What a momentum equation takes from the gradient of the velocity under `scheme`: the gradient
/// itself and what its corrections leave in the cells.
fn explicit(
    scheme: GradScheme,
    (mesh, fv): (&PolyMesh, &FvGeometry),
    u: &[Vec3],
) -> (Vec<Tensor>, [Vec<Vec3>; 3]) {
    let bc = boundary(mesh);
    let phi = flux(mesh, fv, &bc, u);
    let (t, _) = stress::grad(scheme, mesh, fv, &bc, u);
    let nu = vec![1.0; mesh.n_cells()];
    let nu_edge = vec![Some(1.0); mesh.n_faces() - mesh.n_internal_faces()];
    let div = stress::div_dev2_grad_t(scheme, mesh, fv, &bc, u, &nu, &nu_edge);
    let left = |flux: &[Vec3]| {
        let mut left = vec![Vec3::default(); u.len()];
        correction::subtract_divergence_vector(&mut left, (mesh, fv), flux);
        left
    };
    let up = stress::linear_upwind_correction(mesh, fv, &phi, &t);
    let up: Vec<Vec3> = up.iter().zip(&phi).map(|(&c, &x)| c * x).collect();
    let sn = correction::sn_grad_correction_vector(mesh, fv, &t);
    let sn = correction::limit_correction(mesh, fv, u, &sn, 0.5, Vec3::norm);
    (t, [div, left(&up), left(&sn)])
}

#[test]
fn the_sides_are_joined_with_the_turn_between_them() {
    let (mesh, fv) = joined();
    assert_eq!(mesh.periodic_pairs()[0].turns, Some(2));
    assert!(fv.turns());
    assert_eq!(mesh.joined_faces().count(), N[0] * N[2]);
    // Across the period the neighbour is as far as its like is inside the mesh.
    let far = |f: usize| fv.delta(f, mesh.owner()[f], mesh.neighbour()[f]).norm();
    let across: f64 = mesh.joined_faces().map(|(f, _)| far(f)).sum();
    let inside: f64 = (0..mesh.n_internal_faces())
        .filter(|&f| {
            let (o, n) = (place(mesh.owner()[f]), place(mesh.neighbour()[f]));
            (o.0, n.0) == (0, 1)
        })
        .map(far)
        .sum();
    assert!((across - inside).abs() < 1e-12, "{across} {inside}");
    // Every cell is closed.
    let ones = vec![1.0; mesh.n_cells()];
    let edge = vec![Some(1.0); mesh.n_faces() - mesh.n_internal_faces()];
    let g = limited::grad(GradScheme::GaussLinear, &mesh, &fv, &ones, &edge);
    assert!(g.iter().all(|g| g.norm() < 1e-12));
}

#[test]
fn gradients_repeat_from_passage_to_passage() {
    let (mesh, fv) = joined();
    let (u, p, bc) = (vectors(&mesh), scalars(&mesh), boundary(&mesh));
    let edge: Vec<Option<f64>> = (mesh.n_internal_faces()..mesh.n_faces())
        .map(|f| Some(p[mesh.owner()[f]]))
        .collect();
    let phi = flux(&mesh, &fv, &bc, &u);
    assert!(uneven(&ops::surface_integrate(&mesh, &fv, &phi), f64::abs) < 1e-12);
    for scheme in [
        GradScheme::GaussLinear,
        GradScheme::CellLimited(1.0),
        GradScheme::CellLimited(0.5),
        GradScheme::SkewCorrected,
    ] {
        let g = limited::grad(scheme, &mesh, &fv, &p, &edge);
        assert!(uneven(&g, Vec3::norm) < 1e-12, "{scheme:?}");
        let sn = correction::sn_grad_correction(&mesh, &fv, &g);
        let mut left = vec![0.0; u.len()];
        correction::subtract_divergence(&mut left, &mesh, &sn);
        assert!(uneven(&left, f64::abs) < 1e-12, "{scheme:?}");
    }
    for scheme in [GradScheme::GaussLinear, GradScheme::SkewCorrected] {
        let (t, vectors) = explicit(scheme, (&mesh, &fv), &u);
        assert!(uneven(&t, norm) < 1e-12, "{scheme:?}");
        for v in vectors {
            assert!(uneven(&v, Vec3::norm) < 1e-12, "{scheme:?}");
        }
    }
}

/// Limiting a vector component by component depends on the axes, so it does not repeat every
/// sixth of a turn, but it does every half: the same cells with the period somewhere else.
#[test]
fn a_limited_gradient_does_not_depend_on_where_the_period_is() {
    let half = about_z(PI);
    for scheme in [GradScheme::CellLimited(1.0), GradScheme::CellLimited(0.5)] {
        let [a, b] = [0, 1].map(|first| {
            let (mesh, fv) = joined_from(first);
            explicit(scheme, (&mesh, &fv), &vectors_from(first, &mesh))
        });
        for c in 0..a.0.len() {
            let (passage, _) = place(c);
            // The cell of the second mesh in the same place, or half a turn away.
            let (other, turned) = match passage {
                0 => (c + 2 * N[0] * N[1], true),
                _ => (c - N[0] * N[1], false),
            };
            let there = |v: Vec3| if turned { transform(&half, v) } else { v };
            let g = if turned {
                b.0[other].turned(&half)
            } else {
                b.0[other]
            };
            assert!(norm(a.0[c].plus(Tensor::default(), g, 1.0)) < 1e-11, "{c}");
            for (x, y) in a.1.iter().zip(&b.1) {
                assert!((x[c] - there(y[other])).norm() < 1e-11, "{c}");
            }
        }
    }
}

#[test]
fn the_distance_to_the_wall_goes_across_the_turn() {
    let (mesh, fv) = joined();
    let y = wall::wall_distance(&mesh, &fv.geo.cell_centres, &fv.geo.face_centres).unwrap();
    // The wave keeps a distance it has unless another is 1 % less.
    assert!(uneven(&y.cells, f64::abs) < 0.01);
}

#[test]
fn a_momentum_equation_is_solved_across_the_turn() {
    let (mesh, fv) = joined();
    let (u, bc) = (vectors(&mesh), boundary(&mesh));
    let phi = flux(&mesh, &fv, &bc, &u);
    let gamma = vec![0.3; mesh.n_faces()];
    let mut m = VectorMatrix::convection(&mesh, &fv, &bc, &phi, &u, Interpolation::Upwind).unwrap();
    m.sub(&VectorMatrix::laplacian(&mesh, &fv, &bc, &gamma, &u, SnGrad::Uncorrected).unwrap());
    m.relax(&mesh, &u, 0.7);
    let valid = [true; 3];
    assert!(uneven(&m.h(&mesh, &fv, &u, valid), Vec3::norm) < 1e-12);
    let size = |r: &[Vec3]| r.iter().map(|r| r.norm()).sum::<f64>();
    let before = m.residual(&mesh, &u, valid).unwrap();
    assert!(uneven(&before, Vec3::norm) < 1e-12);

    let mut x = u.clone();
    let controls = Controls {
        tolerance: 1e-14,
        rel_tol: 0.0,
        ..Controls::default()
    };
    for _ in 0..12 {
        let done = m
            .solve_segregated(&mesh, &mut x, None, valid, |m, x, _| {
                pbicgstab_dilu(m, x, &controls)
            })
            .unwrap();
        assert_eq!(done.len(), 3);
    }
    let after = m.residual(&mesh, &x, valid).unwrap();
    assert!(
        size(&after) < 1e-10 * size(&before),
        "{:e} {:e}",
        size(&after),
        size(&before)
    );
    assert!(uneven(&x, Vec3::norm) < 1e-10);
}

#[test]
fn sides_that_do_not_close_the_circle_are_refused() {
    let bounds = Aabb {
        min: Vec3::new(1.0, 0.0, 0.0),
        max: Vec3::new(2.0, 1.0, 0.5),
    };
    let mut raw = structured_box_raw(bounds, [3, 4, 1]).unwrap();
    for p in &mut raw.points {
        *p = Vec3::new(p.x * p.y.cos(), p.x * p.y.sin(), p.z);
    }
    turning(&mut raw, "yMin", "yMax");
    turning(&mut raw, "yMax", "yMin");
    let said = |raw: &RawPolyMesh| {
        let joined = PolyMesh::from_raw(raw.clone()).and_then(PolyMesh::join_periodic);
        joined.unwrap_err().to_string()
    };
    assert!(said(&raw).contains("degrees apart"), "{}", said(&raw));
    let p = raw.patches.iter_mut().find(|p| p.name == "yMax").unwrap();
    p.dict = Dictionary::default();
    p.dict.set("neighbourPatch", word("yMin"));
    assert!(said(&raw).contains("same axis"), "{}", said(&raw));
    let p = raw.patches.iter_mut().find(|p| p.name == "yMax").unwrap();
    p.dict.set("transform", word("rotational"));
    assert!(said(&raw).contains("rotationAxis"), "{}", said(&raw));
}

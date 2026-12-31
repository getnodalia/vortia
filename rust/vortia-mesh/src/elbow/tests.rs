use super::*;

#[test]
fn the_elbow_is_closed_and_has_the_volume_of_its_pipes() {
    let e = MixingElbow::default();
    let s = e.surface().unwrap();
    let m = s.summary();
    assert!(
        m.closed(),
        "{} open, {} shared",
        m.open_edges,
        m.non_manifold_edges
    );
    assert_eq!(m.degenerate, 0);
    let names: Vec<&str> = s.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ELBOW_PARTS);
    // Fluent's older tutorial prints the box and the volume of its mesh of this elbow, in inches.
    let box_inches = [m.low, m.high].map(|p| p.map(|x| x / 0.0254));
    for (ours, theirs) in box_inches
        .iter()
        .flatten()
        .zip([-8.0, -9.134633, 0.0, 8.0, 8.0, 2.0])
    {
        assert!((ours - theirs).abs() < 1e-3, "{ours}, not {theirs}");
    }
    let inches = m.volume.unwrap() / 0.0254f64.powi(3);
    assert!((inches / 160.7154 - 1.0).abs() < 0.004, "{inches}");
}

#[test]
fn the_elbow_faces_out_whatever_its_sizes() {
    let wide = MixingElbow {
        bend: 0.3,
        side_diameter: 0.05,
        side_offset: 0.2,
        side_start: 0.5,
        ..MixingElbow::default()
    };
    for e in [MixingElbow::default(), wide] {
        let s = e.surface().unwrap();
        assert!(s.summary().closed());
        assert_eq!(s, s.facing_out());
        let mut turned = s.clone();
        for t in turned.triangles.iter_mut().step_by(3) {
            t.swap(0, 1);
        }
        let signed = |s: &Stl| -> f64 {
            s.triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|i| s.vertices[i as usize]);
                    (a[0] * (b[1] * c[2] - b[2] * c[1])
                        + a[1] * (b[2] * c[0] - b[0] * c[2])
                        + a[2] * (b[0] * c[1] - b[1] * c[0]))
                        / 6.0
                })
                .sum()
        };
        let volume = s.summary().volume.unwrap();
        assert!((signed(&s) - volume).abs() < 1e-12);
        assert!((signed(&turned.facing_out()) - volume).abs() < 1e-12);
    }
}

#[test]
fn an_elbow_that_cannot_be_is_refused() {
    let good = MixingElbow::default();
    for bad in [
        MixingElbow {
            diameter: 0.0,
            ..good
        },
        MixingElbow { bend: 0.02, ..good },
        MixingElbow {
            side_diameter: 0.1,
            ..good
        },
        MixingElbow {
            side_offset: 0.01,
            ..good
        },
        MixingElbow {
            side_offset: 0.5,
            ..good
        },
        MixingElbow {
            side_start: 0.1,
            ..good
        },
        MixingElbow {
            inlet: f64::NAN,
            ..good
        },
    ] {
        assert!(bad.surface().is_err(), "{bad:?}");
    }
}

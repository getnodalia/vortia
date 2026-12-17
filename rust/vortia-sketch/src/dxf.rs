//! The drawing as an ASCII DXF, so a piece can go to any other CAD. Each edge is on the layer
//! named after it, which is how a DXF read back names its edges again.

use std::fmt::Write as _;

use crate::{DEFAULT_PATCH, Entity, PointId, Sketch};

/// A layer name without the characters a DXF does not take.
fn layer(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_control() || "<>/\\\":;?*|=,'`".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

impl Sketch {
    /// The lines, arcs and circles of the sketch, in millimetres.
    pub fn to_dxf(&self) -> String {
        let at = |id: PointId| self.points.get(id).map(|p| (p.x, p.y));
        let mut out = String::from(
            "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n\
             0\nSECTION\n2\nENTITIES\n",
        );
        for (i, entity) in self.entities.iter().enumerate() {
            let on = layer(self.names.get(&i).map_or(DEFAULT_PATCH, String::as_str));
            // Writing to a `String` cannot fail.
            let _ = match *entity {
                Entity::Line { a, b } => match (at(a), at(b)) {
                    (Some(a), Some(b)) => write!(
                        out,
                        "0\nLINE\n8\n{on}\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n",
                        a.0, a.1, b.0, b.1
                    ),
                    _ => Ok(()),
                },
                Entity::Arc { start, end, center } => match (at(start), at(end), at(center)) {
                    (Some(s), Some(e), Some(c)) => {
                        let angle = |p: (f64, f64)| {
                            (p.1 - c.1).atan2(p.0 - c.0).to_degrees().rem_euclid(360.0)
                        };
                        write!(
                            out,
                            "0\nARC\n8\n{on}\n10\n{}\n20\n{}\n40\n{}\n50\n{}\n51\n{}\n",
                            c.0,
                            c.1,
                            (s.0 - c.0).hypot(s.1 - c.1),
                            angle(s),
                            angle(e)
                        )
                    }
                    _ => Ok(()),
                },
                Entity::Circle { center, rim } => match (at(center), at(rim)) {
                    (Some(c), Some(r)) => write!(
                        out,
                        "0\nCIRCLE\n8\n{on}\n10\n{}\n20\n{}\n40\n{}\n",
                        c.0,
                        c.1,
                        (r.0 - c.0).hypot(r.1 - c.1)
                    ),
                    _ => Ok(()),
                },
            };
        }
        out.push_str("0\nENDSEC\n0\nEOF\n");
        out
    }
}

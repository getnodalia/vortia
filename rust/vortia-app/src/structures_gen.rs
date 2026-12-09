// SPDX-License-Identifier: GPL-3.0-or-later
//! What the "Build a structure" section of the Structures page asks for: the numbers of one of the
//! parametric generators of `vortia_struct::generate`, kept between frames so the engineer can
//! come back to them, and the text a blank model starts from.

use vortia_struct::generate::{Generator, TrussKind};

/// The text a blank plane model starts from: a material, a section and one member nothing holds
/// yet, so the drawing tools have something to extend.
pub const BLANK_PLANE: &str =
    "title New structure\nmaterial S275\nsection IPE300\nnode A 0 0\nnode B 5 0\nmember AB A B\n";
/// The text a blank space model starts from.
pub const BLANK_SPACE: &str = "space\ntitle New structure\nmaterial S275\nsection IPE300\nnode A 0 0 0\nnode B 5 0 0\nmember AB A B\n";

/// What kind of structure the builder writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Beam,
    Frame,
    Truss,
    SpaceFrame,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Beam, Kind::Frame, Kind::Truss, Kind::SpaceFrame];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Beam => "Continuous beam",
            Kind::Frame => "Plane frame",
            Kind::Truss => "Truss",
            Kind::SpaceFrame => "Space frame",
        }
    }
}

/// Every number the generators take, so switching kind keeps what was typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Builder {
    pub kind: Kind,
    /// The spans of the beam, in metres.
    pub spans: Vec<f64>,
    /// The bays of a frame along x, in metres.
    pub bays: Vec<f64>,
    /// The bays of a space frame along z, in metres.
    pub bays_z: Vec<f64>,
    /// The storey heights in metres.
    pub storeys: Vec<f64>,
    /// The uniform load in kN/m on beams.
    pub udl: f64,
    /// The horizontal force in kN at each floor.
    pub lateral: f64,
    pub fixed_base: bool,
    pub truss: TrussKind,
    pub span: f64,
    pub height: f64,
    pub panels: usize,
    /// The load in kN on each top node of a truss.
    pub node_load: f64,
    pub material: String,
    /// The section of beams and truss members.
    pub beam_section: String,
    pub column_section: String,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            kind: Kind::Beam,
            spans: vec![5.0, 6.0, 5.0],
            bays: vec![5.0, 5.0],
            bays_z: vec![4.0],
            storeys: vec![3.5, 3.0],
            udl: -20.0,
            lateral: 10.0,
            fixed_base: true,
            truss: TrussKind::Pratt,
            span: 12.0,
            height: 2.0,
            panels: 6,
            node_load: -10.0,
            material: "S275".into(),
            beam_section: "IPE300".into(),
            column_section: "HEA200".into(),
        }
    }
}

impl Builder {
    /// The generator these numbers describe.
    pub fn generator(&self) -> Generator {
        match self.kind {
            Kind::Beam => Generator::ContinuousBeam {
                spans: self.spans.clone(),
                udl: self.udl,
                material: self.material.clone(),
                section: self.beam_section.clone(),
            },
            Kind::Frame => Generator::Frame {
                bays: self.bays.clone(),
                storeys: self.storeys.clone(),
                beam_load: self.udl,
                lateral: self.lateral,
                fixed_base: self.fixed_base,
                material: self.material.clone(),
                column_section: self.column_section.clone(),
                beam_section: self.beam_section.clone(),
            },
            Kind::Truss => Generator::Truss {
                kind: self.truss,
                span: self.span,
                height: self.height,
                panels: self.panels,
                load: self.node_load,
                material: self.material.clone(),
                section: self.beam_section.clone(),
            },
            Kind::SpaceFrame => Generator::SpaceFrame {
                bays_x: self.bays.clone(),
                bays_z: self.bays_z.clone(),
                storeys: self.storeys.clone(),
                beam_load: self.udl,
                lateral: self.lateral,
                material: self.material.clone(),
                column_section: self.column_section.clone(),
                beam_section: self.beam_section.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_the_builder_offers_writes_a_model_by_default() {
        for kind in Kind::ALL {
            let builder = Builder {
                kind,
                ..Builder::default()
            };
            let text = builder.generator().text();
            assert!(text.is_ok(), "{kind:?}: {text:?}");
        }
    }

    #[test]
    fn the_blank_models_open_in_the_drawing_with_nothing_holding_them() {
        assert!(!vortia_struct::is_space(BLANK_PLANE));
        assert!(vortia_struct::is_space(BLANK_SPACE));
        let plane = vortia_struct::text::parse(BLANK_PLANE).expect("plane");
        assert_eq!((plane.nodes.len(), plane.members.len()), (2, 1));
        let space = vortia_struct::parse_space(BLANK_SPACE).expect("space");
        assert_eq!((space.nodes.len(), space.members.len()), (2, 1));
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Ready-made structures in the text format, for learning and for starting a model from.

/// One example: a short id, a title and the model text.
#[derive(Debug, Clone, Copy)]
pub struct Example {
    /// The name used on the command line and in the app.
    pub id: &'static str,
    /// What it is, in English.
    pub title: &'static str,
    /// The model, in the text format of [`crate::text`].
    pub text: &'static str,
}

/// Every example.
pub const ALL: &[Example] = &[
    Example {
        id: "simple",
        title: "Simply supported beam, uniform load",
        text: "title Simply supported beam\nmaterial S275\nsection IPE300\nnode A 0 0\nnode B 6 0\nmember AB A B\nsupport A pin\nsupport B roller\nload member AB udl w=-20\n",
    },
    Example {
        id: "cantilever",
        title: "Cantilever with a tip load",
        text: "title Cantilever\nmaterial S275\nsection IPE240\nnode A 0 0\nnode B 3 0\nmember AB A B\nsupport A fixed\nload node B fy=-15\nload member AB udl w=-4\n",
    },
    Example {
        id: "continuous",
        title: "Three-span continuous beam",
        text: "title Continuous beam\nmaterial S355\nsection IPE360\nnode A 0 0\nnode B 5 0\nnode C 11 0\nnode D 16 0\nmember AB A B\nmember BC B C\nmember CD C D\nsupport A pin\nsupport B roller\nsupport C roller\nsupport D roller\nload member AB udl w=-18\nload member BC udl w=-18\nload member CD udl w=-18\nload member BC point p=-60 a=3\n",
    },
    Example {
        id: "gerber",
        title: "Gerber beam (beam with hinges)",
        text: "title Gerber beam\nmaterial S275\nsection HEA240\nnode A 0 0\nnode B 6 0\nnode C 10 0\nnode D 16 0\nmember AB A B hinge=end\nmember BC B C hinge=start\nmember CD C D\nsupport A pin\nsupport B roller\nsupport D roller\nload member AB udl w=-15\nload member BC point p=-40 a=2\nload member CD udl w=-15\n",
    },
    Example {
        id: "fixed",
        title: "Fixed-fixed beam with a point load and a moment",
        text: "title Fixed-fixed beam\nmaterial S275\nsection IPE200\nnode A 0 0\nnode B 4 0\nmember AB A B\nsupport A fixed\nsupport B fixed\nload member AB point p=-30 a=1.5\nload member AB moment m=10 a=3\n",
    },
    Example {
        id: "portal",
        title: "Portal frame with wind and roof load",
        text: "title Portal frame\nmaterial S275\nsection IPE300\nnode A 0 0\nnode B 0 4\nnode C 6 4\nnode D 6 0\nmember AB A B\nmember BC B C\nmember CD C D\nsupport A fixed\nsupport D pin\nload node B fx=12\nload member BC udl w=-10\n",
    },
    Example {
        id: "truss",
        title: "Warren truss",
        text: "title Warren truss\nmaterial S275\nsection Bar rect b=60 h=60\nnode A 0 0\nnode B 3 0\nnode C 6 0\nnode D 9 0\nnode E 1.5 2.5\nnode F 4.5 2.5\nnode G 7.5 2.5\nmember AB A B truss\nmember BC B C truss\nmember CD C D truss\nmember EF E F truss\nmember FG F G truss\nmember AE A E truss\nmember EB E B truss\nmember BF B F truss\nmember FC F C truss\nmember CG C G truss\nmember GD G D truss\nsupport A pin\nsupport D roller\nload node B fy=-20\nload node C fy=-20\nload node F fy=-10\n",
    },
    Example {
        id: "settlement",
        title: "Two-span beam with a settling support",
        text: "title Settling support\nmaterial S275\nsection IPE240\nnode A 0 0\nnode B 5 0\nnode C 10 0\nmember AB A B\nmember BC B C\nsupport A pin\nsupport B roller dy=-15\nsupport C roller\nload member AB udl w=-10\nload member BC udl w=-10\n",
    },
    Example {
        id: "storeys",
        title: "Three-storey frame with floor masses (try its modes)",
        text: "title Three-storey frame\nmaterial S355\nsection HEA240\nsection IPE300\nnode A 0 0\nnode B 6 0\nnode C 0 3.5\nnode D 6 3.5\nnode E 0 7\nnode F 6 7\nnode G 0 10.5\nnode H 6 10.5\nmember AC A C section=HEA240\nmember CE C E section=HEA240\nmember EG E G section=HEA240\nmember BD B D section=HEA240\nmember DF D F section=HEA240\nmember FH F H section=HEA240\nmember CD C D section=IPE300\nmember EF E F section=IPE300\nmember GH G H section=IPE300\nsupport A fixed\nsupport B fixed\nmass C m=6000\nmass D m=6000\nmass E m=6000\nmass F m=6000\nmass G m=5000\nmass H m=5000\nload node C fx=10\nload node E fx=20\nload node G fx=30\n",
    },
    Example {
        id: "column",
        title: "Slender column under axial load and wind (try its buckling)",
        text: "title Slender column\nmaterial S275\nsection HEA160\nnode A 0 0\nnode B 0 1.25\nnode C 0 2.5\nnode D 0 3.75\nnode E 0 5\nmember AB A B\nmember BC B C\nmember CD C D\nmember DE D E\nsupport A fixed\nload node E fx=3 fy=-120\n",
    },
];

/// Every example of a space frame, in the text format of [`crate::space_text`].
pub const SPACE: &[Example] = &[
    Example {
        id: "tower",
        title: "Braced tower with floor and wind loads",
        text: "space\ntitle Braced tower\nmaterial S355\nsection HEA200\nsection IPE240\nsection Brace circle d=40\nnode A0 -1.5 0 -1.5\nnode B0 1.5 0 -1.5\nnode C0 1.5 0 1.5\nnode D0 -1.5 0 1.5\nnode A1 -1.5 3.5 -1.5\nnode B1 1.5 3.5 -1.5\nnode C1 1.5 3.5 1.5\nnode D1 -1.5 3.5 1.5\nnode A2 -1.5 7 -1.5\nnode B2 1.5 7 -1.5\nnode C2 1.5 7 1.5\nnode D2 -1.5 7 1.5\nnode A3 -1.5 10.5 -1.5\nnode B3 1.5 10.5 -1.5\nnode C3 1.5 10.5 1.5\nnode D3 -1.5 10.5 1.5\nmember CA1 A0 A1 section=HEA200\nmember CB1 B0 B1 section=HEA200\nmember CC1 C0 C1 section=HEA200\nmember CD1 D0 D1 section=HEA200\nmember CA2 A1 A2 section=HEA200\nmember CB2 B1 B2 section=HEA200\nmember CC2 C1 C2 section=HEA200\nmember CD2 D1 D2 section=HEA200\nmember CA3 A2 A3 section=HEA200\nmember CB3 B2 B3 section=HEA200\nmember CC3 C2 C3 section=HEA200\nmember CD3 D2 D3 section=HEA200\nmember BA1 A1 B1 section=IPE240\nmember BB1 B1 C1 section=IPE240\nmember BC1 C1 D1 section=IPE240\nmember BD1 D1 A1 section=IPE240\nmember BA2 A2 B2 section=IPE240\nmember BB2 B2 C2 section=IPE240\nmember BC2 C2 D2 section=IPE240\nmember BD2 D2 A2 section=IPE240\nmember BA3 A3 B3 section=IPE240\nmember BB3 B3 C3 section=IPE240\nmember BC3 C3 D3 section=IPE240\nmember BD3 D3 A3 section=IPE240\nmember XA1 A0 B1 section=Brace truss\nmember XB1 C0 B1 section=Brace truss\nmember XC1 C0 D1 section=Brace truss\nmember XD1 A0 D1 section=Brace truss\nmember XA2 B1 A2 section=Brace truss\nmember XB2 B1 C2 section=Brace truss\nmember XC2 D1 C2 section=Brace truss\nmember XD2 D1 A2 section=Brace truss\nmember XA3 A2 B3 section=Brace truss\nmember XB3 C2 B3 section=Brace truss\nmember XC3 C2 D3 section=Brace truss\nmember XD3 A2 D3 section=Brace truss\nsupport A0 fixed\nsupport B0 fixed\nsupport C0 fixed\nsupport D0 fixed\nload member BA1 udl wy=-12 global\nload member BB1 udl wy=-12 global\nload member BC1 udl wy=-12 global\nload member BD1 udl wy=-12 global\nload member BA2 udl wy=-12 global\nload member BB2 udl wy=-12 global\nload member BC2 udl wy=-12 global\nload member BD2 udl wy=-12 global\nload member BA3 udl wy=-12 global\nload member BB3 udl wy=-12 global\nload member BC3 udl wy=-12 global\nload member BD3 udl wy=-12 global\nload node A3 fx=15 fz=6\nload node B3 fx=15 fz=6\nload node C2 fx=10\nload node D2 fx=10\n",
    },
    Example {
        id: "frame3d",
        title: "Two-level space frame with floor and wind loads",
        text: "space\ntitle Space frame\nmaterial S275\nsection HEA200\nsection IPE300\nnode A 0 0 0\nnode B 6 0 0\nnode C 0 0 4\nnode D 6 0 4\nnode E 0 3.5 0\nnode F 6 3.5 0\nnode G 0 3.5 4\nnode H 6 3.5 4\nmember C1 A E section=HEA200\nmember C2 B F section=HEA200\nmember C3 C G section=HEA200\nmember C4 D H section=HEA200\nmember B1 E F section=IPE300\nmember B2 G H section=IPE300\nmember B3 E G section=IPE300\nmember B4 F H section=IPE300\nsupport A fixed\nsupport B fixed\nsupport C fixed\nsupport D fixed\nload member B1 udl wy=-15 global\nload member B2 udl wy=-15 global\nload member B3 udl wy=-8 global\nload member B4 udl wy=-8 global\nload node F fx=12 fz=5\nload node H fx=12 fz=5\n",
    },
    Example {
        id: "grid",
        title: "Beam grid under a central load",
        text: "space\ntitle Beam grid\nmaterial S275\nsection IPE300\nnode A -3 0 0\nnode B 3 0 0\nnode C 0 0 -2\nnode D 0 0 2\nnode O 0 0 0\nmember AO A O\nmember OB O B\nmember CO C O\nmember OD O D\nsupport A pin rx\nsupport B roller rx\nsupport C pin rz\nsupport D roller rz\nload node O fy=-40\n",
    },
    Example {
        id: "tripod",
        title: "Space truss: a tripod under a load",
        text: "space\ntitle Tripod\nmaterial S235\nsection Bar circle d=60\nnode A 0 0 0\nnode B 4 0 0\nnode C 2 0 3.4\nnode T 2 3 1.1\nmember AT A T truss\nmember BT B T truss\nmember CT C T truss\nsupport A pin\nsupport B pin\nsupport C pin\nload node T fy=-30 fx=6\n",
    },
    Example {
        id: "corner",
        title: "L-shaped arm in torsion",
        text: "space\ntitle Arm in torsion\nmaterial S275\nsection IPE200\nnode A 0 0 0\nnode B 3 0 0\nnode C 3 0 2.5\nmember AB A B\nmember BC B C\nsupport A fixed\nload node C fy=-8\nload member AB udl wy=-3 global\n",
    },
];

/// The space example with this id.
pub fn find_space(id: &str) -> Option<&'static Example> {
    SPACE.iter().find(|e| e.id.eq_ignore_ascii_case(id))
}

/// The example with this id.
pub fn find(id: &str) -> Option<&'static Example> {
    ALL.iter().find(|e| e.id.eq_ignore_ascii_case(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_reads_and_solves_in_equilibrium() {
        for e in ALL {
            let model = crate::text::parse(e.text).unwrap_or_else(|err| panic!("{}: {err}", e.id));
            let s = crate::solve(&model).unwrap_or_else(|err| panic!("{}: {err}", e.id));
            let worst = s.residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
            assert!(
                worst <= 1e-6 * s.scale.max(1.0),
                "{} is out of balance by {worst}",
                e.id
            );
        }
    }

    #[test]
    fn every_space_example_reads_and_solves_in_equilibrium() {
        for e in SPACE {
            assert!(crate::is_space(e.text), "{} is not a space text", e.id);
            let model = crate::parse_space(e.text).unwrap_or_else(|err| panic!("{}: {err}", e.id));
            let s = crate::solve_space(&model).unwrap_or_else(|err| panic!("{}: {err}", e.id));
            let worst = s.residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
            assert!(
                worst <= 1e-6 * s.scale.max(1.0),
                "{} is out of balance by {worst}",
                e.id
            );
        }
    }

    #[test]
    fn ids_are_unique_and_found() {
        for e in SPACE {
            assert_eq!(SPACE.iter().filter(|o| o.id == e.id).count(), 1);
            assert!(
                ALL.iter().all(|o| o.id != e.id),
                "{} is also a plane example",
                e.id
            );
            assert!(find_space(e.id).is_some());
        }
        for e in ALL {
            assert_eq!(ALL.iter().filter(|o| o.id == e.id).count(), 1);
            assert!(find(e.id).is_some());
        }
    }
}

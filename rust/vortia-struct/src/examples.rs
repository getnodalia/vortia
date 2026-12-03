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
];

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
    fn ids_are_unique_and_found() {
        for e in ALL {
            assert_eq!(ALL.iter().filter(|o| o.id == e.id).count(), 1);
            assert!(find(e.id).is_some());
        }
    }
}

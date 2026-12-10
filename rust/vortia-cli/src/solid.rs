// SPDX-License-Identifier: GPL-3.0-or-later
//! `vortia solids`: a solid model of tetrahedra, hexahedra and prisms from an Abaqus-style `.inp`
//! deck (also what CalculiX reads), solved by linear elasticity.

use std::io::Write as _;
use std::process::ExitCode;

use vortia_fem::abaqus_solid::read_abaqus_solid;
use vortia_fem::solve_mesh;

use crate::usage_error;

/// `vortia solids FILE.inp [displacements]`.
pub fn run(args: &[&str]) -> ExitCode {
    let (file, list) = match args {
        [file] => (*file, false),
        [file, "displacements"] => (*file, true),
        _ => return usage_error("solids takes a FILE.inp and, optionally, displacements"),
    };
    let text = match std::fs::read(file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            fail!("cannot read {}: {}", file, e);
            return ExitCode::FAILURE;
        }
    };
    let deck = match read_abaqus_solid(&text) {
        Ok(d) => d,
        Err(e) => {
            fail!("{file}: {}", crate::say(&e.to_string()));
            return ExitCode::FAILURE;
        }
    };
    for note in &deck.notes {
        eprintln!("vortia: {}", crate::say(note));
    }
    let solution = match solve_mesh(&deck.model) {
        Ok(s) => s,
        Err(e) => {
            fail!("{file}: {}", crate::say(&e.to_string()));
            return ExitCode::FAILURE;
        }
    };
    if list {
        for (id, u) in deck.node_ids.iter().zip(&solution.displacement) {
            out!("{id} {:.9e} {:.9e} {:.9e}", u[0], u[1], u[2]);
        }
        return ExitCode::SUCCESS;
    }
    out!(
        "{}",
        crate::say(&format!(
            "{} nodes, {} elements, {} supports",
            deck.model.nodes.len(),
            deck.model.elements.len(),
            deck.model.fixed.len()
        ))
    );
    out!("volume {:.6e}", solution.volume);
    out!("max displacement {:.6e}", solution.max_displacement);
    out!("max von Mises {:.6e}", solution.max_von_mises);
    out!(
        "applied {:.6e} {:.6e} {:.6e}",
        solution.applied[0],
        solution.applied[1],
        solution.applied[2]
    );
    out!(
        "reactions {:.6e} {:.6e} {:.6e}",
        solution.reactions[0],
        solution.reactions[1],
        solution.reactions[2]
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_fails_without_a_panic() {
        assert_eq!(run(&["/nonexistent/deck.inp"]), ExitCode::FAILURE);
    }

    #[test]
    fn a_deck_is_solved_and_a_bad_one_refused() {
        let dir = std::env::temp_dir().join(format!("vortia-solids-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let good = dir.join("bar.inp");
        std::fs::write(
            &good,
            "*NODE\n1,0,0,0\n2,1,0,0\n3,1,1,0\n4,0,1,0\n5,0,0,1\n6,1,0,1\n7,1,1,1\n8,0,1,1\n\
             *ELEMENT, TYPE=C3D8, ELSET=E\n1,1,2,3,4,5,6,7,8\n*NSET, NSET=F\n1,4,5,8\n*NSET, NSET=P\n2,3,6,7\n\
             *MATERIAL, NAME=M\n*ELASTIC\n210000.,0.3\n*SOLID SECTION, ELSET=E, MATERIAL=M\n\
             *BOUNDARY\nF,1,3\n*STEP\n*STATIC\n*CLOAD\nP,1,25.\n*END STEP\n",
        )
        .expect("write");
        let path = good.to_string_lossy().into_owned();
        assert_eq!(run(&[path.as_str()]), ExitCode::SUCCESS);
        assert_eq!(run(&[path.as_str(), "displacements"]), ExitCode::SUCCESS);
        let bad = dir.join("bad.inp");
        std::fs::write(&bad, "*NODE\n1,0,0,0\n*CONTACT PAIR\n").expect("write");
        assert_eq!(run(&[bad.to_string_lossy().as_ref()]), ExitCode::FAILURE);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

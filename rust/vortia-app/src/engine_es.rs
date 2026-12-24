// SPDX-License-Identifier: GPL-3.0-or-later
//! What the engines refuse, in the language of the window.
//!
//! The templates and the test that keeps them complete live in `vortia_lang`, which the command
//! line shares. This is the part that knows the current language.

use crate::i18n::{Lang, current};

/// The message in the current language.
pub fn message(english: &str) -> String {
    translate(current(), english)
}

/// The message in `lang`: English as it is, Spanish through the templates.
pub fn translate(lang: Lang, english: &str) -> String {
    match lang {
        Lang::Es => vortia_lang::spanish(english),
        // The engines' own messages have Spanish only.
        _ => english.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_left_alone() {
        assert_eq!(
            translate(Lang::En, "The model has no nodes"),
            "The model has no nodes"
        );
    }

    #[test]
    fn spanish_goes_through_the_shared_templates() {
        assert_eq!(
            translate(Lang::Es, "Member AB has no section"),
            "La barra AB no tiene perfil"
        );
    }
}

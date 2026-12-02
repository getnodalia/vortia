// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish templates, read from `data/*.tsv`.
//!
//! They are plain data, a line each, so a translator edits a table and not Rust, and the tool
//! that looks for copied code does not mistake the shape of a table for duplicated logic.

use std::sync::OnceLock;

/// A pair of an English text and its Spanish.
pub(crate) type Pair = (String, String);

/// Messages, `{}` for a value and `{q}` for a quantity named in the message.
pub(crate) fn templates() -> &'static [Pair] {
    static TABLE: OnceLock<Vec<Pair>> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/templates.tsv")))
}

/// Quantities, in lower case, with their Spanish and the article.
pub(crate) fn quantities() -> &'static [Pair] {
    static TABLE: OnceLock<Vec<Pair>> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/quantities.tsv")))
}

/// The lines of a table: `English<TAB>Spanish`, `#` for a comment, blank lines skipped. A line
/// without a tab is not a pair and is left out; the tests catch it.
fn parse(text: &str) -> Vec<Pair> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .map(|(en, es)| (unescape(en), unescape(es)))
        .collect()
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_a_table_is_a_pair() {
        for (name, data) in [
            ("templates", include_str!("../data/templates.tsv")),
            ("quantities", include_str!("../data/quantities.tsv")),
        ] {
            for (n, line) in data.lines().enumerate() {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let (en, es) = line
                    .split_once('\t')
                    .unwrap_or_else(|| panic!("{name}.tsv line {}: no tab", n + 1));
                assert!(
                    !en.is_empty() && !es.is_empty() && !es.contains('\t'),
                    "{name}.tsv line {}: not a pair",
                    n + 1
                );
            }
        }
    }

    #[test]
    fn the_tables_are_not_empty_and_unescape_works() {
        assert!(templates().len() > 150, "{}", templates().len());
        assert!(quantities().len() > 150, "{}", quantities().len());
        assert_eq!(unescape(r"a\tb\nc\\d"), "a\tb\nc\\d");
    }
}

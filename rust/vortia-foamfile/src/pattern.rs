// SPDX-License-Identifier: MIT OR Apache-2.0
//! The regular expressions case files name several patches or fields at once with:
//! `"(U|k|epsilon)Final"`, `".*Wall"`, `"proc[0-9]+.*"`.

/// Longer than any key somebody writes; it bounds how deep the groups may go.
const MAX_PATTERN: usize = 1000;
/// How many steps a match may take.
const BUDGET: usize = 20_000;

/// One sign of a pattern.
enum Sign {
    Open,
    Close,
    Or,
    /// `*`, `+` and `?`: how few of what comes before, and whether there may be many.
    Times(usize, bool),
    Any,
    One(char),
    /// `[a-z_]`, or what is not in it.
    Among(Vec<(char, char)>, bool),
}

impl Sign {
    fn takes(&self, c: char) -> bool {
        match self {
            Self::Any => true,
            Self::One(own) => *own == c,
            Self::Among(ranges, inside) => {
                ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) == *inside
            }
            _ => false,
        }
    }
}

/// Whether `pattern`, a regular expression, takes the whole of `name`. It knows characters,
/// `.`, `[…]`, `\` before a sign that stands for itself, groups, `|`, and `*`, `+` and `?`.
pub fn matches(pattern: &str, name: &str) -> bool {
    if pattern == name {
        return true;
    }
    let Some(signs) = signs(pattern) else {
        return false;
    };
    let text: Vec<char> = name.chars().collect();
    let mut budget = BUDGET;
    either(&signs, &text, &[0], &mut budget).contains(&text.len())
}

/// The signs of a pattern; `None` for one that is not written right.
fn signs(pattern: &str) -> Option<Vec<Sign>> {
    if pattern.chars().count() > MAX_PATTERN {
        return None;
    }
    let mut out = Vec::new();
    let mut open = 0_usize;
    let mut rest = pattern.chars().peekable();
    while let Some(c) = rest.next() {
        out.push(match c {
            '(' => {
                open += 1;
                Sign::Open
            }
            ')' => {
                open = open.checked_sub(1)?;
                Sign::Close
            }
            '|' => Sign::Or,
            '*' => Sign::Times(0, true),
            '+' => Sign::Times(1, true),
            '?' => Sign::Times(0, false),
            '.' => Sign::Any,
            '\\' => Sign::One(rest.next()?),
            '[' => {
                let inside = rest.next_if_eq(&'^').is_none();
                let mut ranges = Vec::new();
                loop {
                    let first = rest.next()?;
                    if first == ']' && !ranges.is_empty() {
                        break;
                    }
                    let mut last = first;
                    if rest.next_if_eq(&'-').is_some() {
                        if rest.next_if_eq(&']').is_some() {
                            ranges.extend([(first, first), ('-', '-')]);
                            break;
                        }
                        last = rest.next()?;
                    }
                    ranges.push((first, last));
                }
                Sign::Among(ranges, inside)
            }
            c => Sign::One(c),
        });
    }
    (open == 0).then_some(out)
}

/// Every place in `text` the alternatives of `pattern` can reach from `starts`.
fn either(pattern: &[Sign], text: &[char], starts: &[usize], budget: &mut usize) -> Vec<usize> {
    let mut depth = 0_usize;
    let mut out = Vec::new();
    for branch in pattern.split(|sign| {
        match sign {
            Sign::Open => depth += 1,
            Sign::Close => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && matches!(sign, Sign::Or)
    }) {
        out.extend(one_after_another(branch, text, starts, budget));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Every place a pattern with no alternatives of its own can reach from `starts`.
fn one_after_another(
    mut pattern: &[Sign],
    text: &[char],
    starts: &[usize],
    budget: &mut usize,
) -> Vec<usize> {
    let mut at = starts.to_vec();
    while let Some((first, after)) = pattern.split_first() {
        // What is repeated: a group, without its brackets, or one sign.
        let (group, after) = if matches!(first, Sign::Open) {
            let mut depth = 1_usize;
            let close = after.iter().position(|sign| {
                match sign {
                    Sign::Open => depth += 1,
                    Sign::Close => depth = depth.saturating_sub(1),
                    _ => {}
                }
                depth == 0
            });
            let Some((group, [_, after @ ..])) = close.and_then(|c| after.split_at_checked(c))
            else {
                return Vec::new();
            };
            (Some(group), after)
        } else {
            (None, after)
        };
        let (least, many, after) = match after.split_first() {
            Some((Sign::Times(least, many), after)) => (*least, *many, after),
            _ => (1, false, after),
        };
        let most = if many { text.len() + 1 } else { 1 };
        let mut reached = Vec::new();
        let mut layer = at;
        for count in 0..=most {
            if count >= least {
                reached.extend_from_slice(&layer);
            }
            if count == most || layer.is_empty() || *budget == 0 {
                break;
            }
            *budget -= 1;
            layer = match group {
                Some(group) => either(group, text, &layer, budget),
                None => (layer.iter())
                    .filter(|&&p| text.get(p).is_some_and(|&c| first.takes(c)))
                    .map(|p| p + 1)
                    .collect(),
            };
        }
        reached.sort_unstable();
        reached.dedup();
        at = reached;
        pattern = after;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn a_pattern_takes_the_whole_name() {
        for (pattern, takes, leaves) in [
            (
                "(U|k|epsilon)Final",
                &["UFinal", "epsilonFinal"][..],
                &["U", "kFinals"][..],
            ),
            ("(U|k|epsilon)", &["k"], &["kFinal", "(U"]),
            ("alpha.*", &["alpha.water", "alpha"], &["beta"]),
            ("(p|pFinal)", &["p", "pFinal"], &["pF"]),
            ("p", &["p"], &["pFinal"]),
            ("a?b+", &["abbb", "b"], &["a", "aab"]),
            ("((", &["(("], &["x", ""]),
            // What tutorials name their patches with.
            (".*", &["inlet", ""], &[]),
            (".*Wall", &["lowerWall", "Wall"], &["lowerWalls"]),
            ("(lower|upper)Wall", &["upperWall"], &["lower"]),
            ("(front|back|wall.*)", &["back", "walls"], &["awall"]),
            (
                "motorBike_.*|ground",
                &["ground", "motorBike_seat"],
                &["motorBike"],
            ),
            (
                "proc[0-9]+to[0-9]+",
                &["proc10to3"],
                &["procto3", "procAto3"],
            ),
            ("[^x-z]*", &["inlet"], &["y"]),
            ("side[12-]", &["side1", "side-"], &["side3"]),
            (r"a\.b", &["a.b"], &["a-b"]),
            ("((a|b)c)*", &["", "acbc"], &["acb"]),
        ] {
            for name in takes {
                assert!(matches(pattern, name), "{pattern} {name}");
            }
            for name in leaves {
                assert!(!matches(pattern, name), "{pattern} {name}");
            }
        }
    }

    #[test]
    fn a_pattern_made_to_take_for_ever_ends() {
        let long = "a".repeat(5000);
        assert!(!matches("((a*)*)*b", &long));
        assert!(!matches(&"(".repeat(200_000), "a"));
        assert!(!matches(&"(a*".repeat(300), &long));
        for broken in ["[", "[a", "[a-", "\\", ")", "a)(", "*", "|)"] {
            assert!(!matches(broken, "a"), "{broken}");
        }
    }
}

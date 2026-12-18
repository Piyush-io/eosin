//! What a slide's file name says: its case, block and stain.
//!
//! Vendor batches name slides `<case>-<year><block>[-<stain>]`, with dashes, case and spacing as
//! each scanner operator types them:
//!
//! - `AB-1001-25C-BCL-6` is case AB-1001, block C, stain BCL-6;
//! - `AB-1001-25A` (no stain) is the H&E of block A;
//! - `ab-1001-25-a-cd20` spells the block as its own token;
//! - `ab-1002-25-ms10-p53` has a multi-letter block, MS10;
//! - `AB-1001-25A-C-Ki67` is a stain on blocks A and C;
//! - `AB-1003-25C-AMACR-RPT` and `ab-1002-25-ms10-p16 new` are a repeat and a re-cut.

use serde::Serialize;

/// The H&E's name: a slide whose file name has no stain suffix.
pub const HE: &str = "H&E";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SlideName {
    /// The case, as `AB-1001`; none when the name doesn't follow the convention.
    pub case: Option<String>,
    /// The year as written (`25`).
    pub year: Option<String>,
    /// The block or blocks (`C`, `MS10`, `A+C`), upper case.
    pub block: Option<String>,
    /// The stain (`BCL-6`, `CD20`, `Ki67`), [`HE`] when there is none.
    pub stain: String,
    /// A note after the stain: `repeat`, `new`.
    pub note: Option<String>,
}

impl SlideName {
    pub fn is_he(&self) -> bool {
        self.stain == HE
    }

    /// The stain with its note, as a list shows it: `AMACR (repeat)`.
    pub fn label(&self) -> String {
        match &self.note {
            Some(n) => format!("{} ({n})", self.stain),
            None => self.stain.clone(),
        }
    }
}

/// Markers as pathologists write them, by their lower-case spelling. Anything else is written
/// in capitals when short (an abbreviation) and as typed otherwise.
const CANONICAL: &[(&str, &str)] = &[
    ("ki67", "Ki67"),
    ("ki-67", "Ki-67"),
    ("p53", "p53"),
    ("p16", "p16"),
    ("p63", "p63"),
    ("p40", "p40"),
    ("synaptophysin", "Synaptophysin"),
    ("chromogranin", "Chromogranin"),
    ("desmin", "Desmin"),
    ("vimentin", "Vimentin"),
    ("calretinin", "Calretinin"),
    ("gata3", "GATA3"),
    ("he", HE),
    ("h&e", HE),
    ("hande", HE),
];

/// Suffixes that qualify a stain rather than name it.
const NOTES: &[(&str, &str)] = &[("rpt", "repeat"), ("repeat", "repeat"), ("new", "new"), ("recut", "recut"), ("redo", "redo")];

/// Reads a file stem (no extension).
pub fn parse(stem: &str) -> SlideName {
    // Tokens split on dashes and underscores; a space inside a token ("p16 new", "Pax 5") is kept
    // for now and handled per token below.
    let tokens: Vec<&str> = stem.split(['-', '_']).map(str::trim).filter(|t| !t.is_empty()).collect();
    let unparsed = || SlideName { case: None, year: None, block: None, stain: stem.trim().to_string(), note: None };
    // <letters>-<digits>: the case.
    let (Some(prefix), Some(number)) = (tokens.first(), tokens.get(1)) else { return unparsed() };
    if !prefix.chars().all(|c| c.is_ascii_alphabetic()) || !number.chars().all(|c| c.is_ascii_digit()) {
        return unparsed();
    }
    let case = format!("{}-{}", prefix.to_ascii_uppercase(), number);
    let mut rest = &tokens[2..];
    // <year><block> or <year> <block>.
    let Some(yb) = rest.first() else {
        return SlideName { case: Some(case), year: None, block: None, stain: HE.into(), note: None };
    };
    let digits: String = yb.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        // No year: the remainder is the stain.
        let (stain, note) = stain_and_note(rest);
        return SlideName { case: Some(case), year: None, block: None, stain, note };
    }
    let year = Some(digits.clone());
    let mut blocks: Vec<String> = Vec::new();
    let after_year = &yb[digits.len()..];
    rest = &rest[1..];
    if !after_year.is_empty() {
        blocks.push(after_year.to_ascii_uppercase());
    } else if let Some(b) = rest.first()
        && is_block(b)
    {
        blocks.push(b.to_ascii_uppercase());
        rest = &rest[1..];
    }
    // A single letter followed by a longer token is another block (`25A-C-Ki67`); two single
    // letters in a row are a stain's name (`a-s-c`).
    while rest.len() >= 2 && is_letter(rest[0]) && !is_letter(rest[1]) && !blocks.is_empty() {
        blocks.push(rest[0].to_ascii_uppercase());
        rest = &rest[1..];
    }
    let (stain, note) = stain_and_note(rest);
    SlideName { case: Some(case), year, block: (!blocks.is_empty()).then(|| blocks.join("+")), stain, note }
}

fn is_letter(t: &str) -> bool {
    t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic())
}

/// A block written as its own token: a letter, or letters then digits (`MS10`), at most 5 long.
fn is_block(t: &str) -> bool {
    if t.is_empty() || t.len() > 5 || t.contains(' ') {
        return false;
    }
    let letters = t.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = t[letters..].chars().all(|c| c.is_ascii_digit());
    letters >= 1 && digits && (letters == 1 || letters < t.len())
}

fn stain_and_note(tokens: &[&str]) -> (String, Option<String>) {
    let mut tokens: Vec<&str> = tokens.to_vec();
    let mut note = None;
    // A note as the last token (`-RPT`) or the last word of it (`p16 new`).
    if let Some(last) = tokens.last().copied() {
        if let Some(n) = note_word(last) {
            note = Some(n.to_string());
            tokens.pop();
        } else if let Some((head, tail)) = last.rsplit_once(' ')
            && let Some(n) = note_word(tail)
        {
            note = Some(n.to_string());
            *tokens.last_mut().unwrap() = head.trim();
        }
    }
    if tokens.is_empty() {
        return (HE.into(), note);
    }
    (tidy_stain(&tokens), note)
}

fn note_word(w: &str) -> Option<&'static str> {
    NOTES.iter().find(|(k, _)| w.eq_ignore_ascii_case(k)).map(|(_, v)| *v)
}

fn tidy_stain(tokens: &[&str]) -> String {
    let joined = tokens.join("-");
    let lower = joined.to_ascii_lowercase();
    if let Some((_, c)) = CANONICAL.iter().find(|(k, _)| *k == lower) {
        return (*c).to_string();
    }
    let typed_in_one_case = joined == lower || joined == joined.to_ascii_uppercase();
    if typed_in_one_case && joined.chars().filter(|c| c.is_ascii_alphabetic()).count() <= 6 {
        // An abbreviation: CD20, ER, BCL-6, PAX 5, WT-1, S-C.
        joined.to_ascii_uppercase()
    } else if typed_in_one_case {
        // A word typed all lower or upper case: capitalise it (SYNAPTOPHYSIN -> Synaptophysin).
        let mut c = lower.chars();
        c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> (Option<String>, Option<String>, String, Option<String>) {
        let n = parse(s);
        (n.case, n.block, n.stain, n.note)
    }
    fn s(v: &str) -> Option<String> {
        Some(v.to_string())
    }

    #[test]
    fn the_brief_example() {
        assert_eq!(p("AB-1001-25C-BCL-6"), (s("AB-1001"), s("C"), "BCL-6".into(), None));
    }

    #[test]
    fn no_suffix_is_the_he() {
        let n = parse("AB-1001-25A");
        assert!(n.is_he());
        assert_eq!(n.block, s("A"));
        assert_eq!(n.year, s("25"));
        assert_eq!(p("AB-1002-25-MS10"), (s("AB-1002"), s("MS10"), HE.into(), None));
    }

    #[test]
    fn lower_case_names_with_the_block_on_its_own() {
        assert_eq!(p("ab-1001-25-a-cd20"), (s("AB-1001"), s("A"), "CD20".into(), None));
        assert_eq!(p("ab-1004-25-a-er"), (s("AB-1004"), s("A"), "ER".into(), None));
        assert_eq!(p("ab-1002-25-ms10-p53"), (s("AB-1002"), s("MS10"), "p53".into(), None));
        assert_eq!(p("ab-1002-25-ms10-wt-1"), (s("AB-1002"), s("MS10"), "WT-1".into(), None));
    }

    #[test]
    fn two_blocks_and_two_letter_stains() {
        assert_eq!(p("AB-1001-25A-C-Ki67"), (s("AB-1001"), s("A+C"), "Ki67".into(), None));
        assert_eq!(p("ab-1004-25-a-s-c"), (s("AB-1004"), s("A"), "S-C".into(), None));
    }

    #[test]
    fn notes_and_spaces() {
        assert_eq!(p("AB-1003-25C-AMACR-RPT"), (s("AB-1003"), s("C"), "AMACR".into(), s("repeat")));
        assert_eq!(p("ab-1002-25-ms10-p16 new"), (s("AB-1002"), s("MS10"), "p16".into(), s("new")));
        assert_eq!(p("AB-1001-25A-Pax 5"), (s("AB-1001"), s("A"), "Pax 5".into(), None));
        assert_eq!(parse("AB-1003-25C-AMACR-RPT").label(), "AMACR (repeat)");
    }

    #[test]
    fn mixed_case_words_are_kept_and_markers_canonicalised() {
        assert_eq!(p("AB-1004-25A-Synaptophysin").2, "Synaptophysin");
        assert_eq!(p("AB-1001-25C-MUM-1").2, "MUM-1");
        assert_eq!(p("AB-1001-25C-CD-21").2, "CD-21");
        assert_eq!(p("AB-1003-25C-HMWCK").2, "HMWCK");
        assert_eq!(p("AB-1003-25C-P63").2, "p63");
    }

    #[test]
    fn a_name_off_the_convention_is_all_stain() {
        let n = parse("random scan");
        assert_eq!(n.case, None);
        assert_eq!(n.stain, "random scan");
    }
}

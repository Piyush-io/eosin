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
//! - `AB-1003-25C-AMACR-RPT` and `ab-1002-25-ms10-p16 new` are a repeat and a re-cut;
//! - `AB-1005-25A-ER-RESCAN` is a rescan, `AB-1006-25-LMO-2-RPT-2` the second repeat of LMO-2,
//!   and `AB-1006-25-CD23RPT` a repeat with the note glued on.
//!
//! The stain keeps the vendor's spelling and case. Only known markers (`Ki67`, `p53`) take their
//! usual spelling, and a short abbreviation typed in lower case is read in capitals (`cd20` is
//! CD20); a stain name is never title-cased.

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
    /// A note after the stain, never part of it: `repeat`, `repeat 2`, `rescan`, `new`.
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
    // SATB2, also with the space a scanner operator sometimes types into it.
    ("satb2", "SATB2"),
    ("sat b2", "SATB2"),
    ("heppar-1", "HepPar-1"),
    ("heppar1", "HepPar-1"),
    ("hep par-1", "HepPar-1"),
    ("he", HE),
    ("h&e", HE),
    ("hande", HE),
];

/// Suffixes that qualify a stain rather than name it.
const NOTES: &[(&str, &str)] = &[
    ("rpt", "repeat"),
    ("repeat", "repeat"),
    ("rescan", "rescan"),
    ("new", "new"),
    ("recut", "recut"),
    ("redo", "redo"),
];

/// Notes a scanner operator glues onto the stain without a dash (`CD23RPT`). Only these: a
/// shorter note word (`new`) could end a real marker's name.
const GLUED: &[&str] = &["rpt", "rescan"];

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
    let note = take_note(&mut tokens);
    if tokens.is_empty() {
        return (HE.into(), note);
    }
    (tidy_stain(&tokens), note)
}

/// Takes a note off the end of the stain's tokens:
/// - a note token, with a count after it or glued on (`-RPT`, `-RPT-2`, `-RPT2`, `-RESCAN`);
/// - a note glued to the stain (`-CD23RPT`);
/// - a note as the last word of a token (`p16 new`).
///
/// A number after a stain is part of its name (`LMO-2`, `WT-1`) unless a note comes before it.
fn take_note(tokens: &mut Vec<&str>) -> Option<String> {
    let last = *tokens.last()?;
    // `RPT-2`: a count after a note.
    if last.chars().all(|c| c.is_ascii_digit())
        && tokens.len() >= 2
        && let Some(n) = note_word(tokens[tokens.len() - 2])
    {
        tokens.truncate(tokens.len() - 2);
        return Some(format!("{n} {last}"));
    }
    // `RPT` or `RPT2`.
    let word = last.trim_end_matches(|c: char| c.is_ascii_digit());
    if let Some(n) = note_word(word) {
        let count = &last[word.len()..];
        tokens.pop();
        return Some(if count.is_empty() { n.to_string() } else { format!("{n} {count}") });
    }
    // `CD23RPT`: the stain, then the note with no dash.
    let lower = last.to_ascii_lowercase();
    if let Some(glued) = GLUED.iter().find(|g| lower.len() >= g.len() + 2 && lower.ends_with(**g)) {
        let n = note_word(glued).expect("every glued note is a note");
        *tokens.last_mut().unwrap() = &last[..last.len() - glued.len()];
        return Some(n.to_string());
    }
    // `p16 new`.
    if let Some((head, tail)) = last.rsplit_once(' ')
        && let Some(n) = note_word(tail)
    {
        *tokens.last_mut().unwrap() = head.trim();
        return Some(n.to_string());
    }
    None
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
    if joined == lower && joined.chars().filter(|c| c.is_ascii_alphabetic()).count() <= 6 {
        // An abbreviation typed in lower case: cd20 -> CD20, wt-1 -> WT-1, s-c -> S-C.
        joined.to_ascii_uppercase()
    } else {
        // As the vendor typed it: ER, HMWCK, Pax 5, CALRETININ-X.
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
    fn a_rescan_is_a_note_not_part_of_the_stain() {
        assert_eq!(p("AB-1005-25A-ER-RESCAN"), (s("AB-1005"), s("A"), "ER".into(), s("rescan")));
        assert_eq!(parse("AB-1005-25A-ER-RESCAN").label(), "ER (rescan)");
        assert_eq!(p("ab-1005-25a-er-rescan"), (s("AB-1005"), s("A"), "ER".into(), s("rescan")));
        assert_eq!(p("AB-1005-25A-RESCAN"), (s("AB-1005"), s("A"), HE.into(), s("rescan")));
    }

    #[test]
    fn repeats_with_a_count_or_glued_on() {
        assert_eq!(p("AB-1006-25-LMO-2-RPT-2"), (s("AB-1006"), None, "LMO-2".into(), s("repeat 2")));
        assert_eq!(p("AB-1006-25-CD23RPT"), (s("AB-1006"), None, "CD23".into(), s("repeat")));
        assert_eq!(p("AB-1006-25B-CD10-RPT2"), (s("AB-1006"), s("B"), "CD10".into(), s("repeat 2")));
        assert_eq!(p("AB-1006-25B-BCL-6-RPT"), (s("AB-1006"), s("B"), "BCL-6".into(), s("repeat")));
    }

    #[test]
    fn numbers_in_real_stain_names_stay() {
        assert_eq!(p("AB-1006-25-LMO-2"), (s("AB-1006"), None, "LMO-2".into(), None));
        assert_eq!(p("AB-1001-25C-CD-21"), (s("AB-1001"), s("C"), "CD-21".into(), None));
        assert_eq!(p("AB-1001-25C-BCL-6"), (s("AB-1001"), s("C"), "BCL-6".into(), None));
        assert_eq!(p("AB-1001-25C-MUM-1"), (s("AB-1001"), s("C"), "MUM-1".into(), None));
        assert_eq!(p("ab-1002-25-ms10-wt-1"), (s("AB-1002"), s("MS10"), "WT-1".into(), None));
    }

    #[test]
    fn stains_keep_the_vendors_case() {
        // Never title-cased: an upper-case name stays upper case, a mixed one stays as typed.
        assert_eq!(p("AB-1004-25A-CALRETININX").2, "CALRETININX");
        assert_eq!(p("AB-1004-25A-SYNAPTOPHYSIN").2, "Synaptophysin", "a known marker keeps its usual spelling");
        assert_eq!(p("AB-1004-25A-Cyclin D1").2, "Cyclin D1");
        assert_eq!(p("ab-1004-25-a-er").2, "ER");
    }

    #[test]
    fn satb2_with_a_stray_space_is_one_marker() {
        assert_eq!(p("AB-1007-26-Sat B2"), (s("AB-1007"), None, "SATB2".into(), None));
        assert_eq!(p("ab-1007-26-a-satb2"), (s("AB-1007"), s("A"), "SATB2".into(), None));
        assert_eq!(p("AB-1007-26B-SATB2-RPT"), (s("AB-1007"), s("B"), "SATB2".into(), s("repeat")));
    }

    #[test]
    fn heppar_1_takes_its_usual_spelling() {
        assert_eq!(p("ab-1008-24-a-heppar-1"), (s("AB-1008"), s("A"), "HepPar-1".into(), None));
        assert_eq!(p("AB-1008-24A-HEPPAR-1"), (s("AB-1008"), s("A"), "HepPar-1".into(), None));
        assert_eq!(p("AB-1008-24A-HepPar1"), (s("AB-1008"), s("A"), "HepPar-1".into(), None));
        assert_eq!(p("AB-1008-24A-HEPPAR-1-RPT-2"), (s("AB-1008"), s("A"), "HepPar-1".into(), s("repeat 2")));
    }

    #[test]
    fn a_name_off_the_convention_is_all_stain() {
        let n = parse("random scan");
        assert_eq!(n.case, None);
        assert_eq!(n.stain, "random scan");
    }
}

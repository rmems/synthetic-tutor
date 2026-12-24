//! Stage 2 — decontamination against the held-out eval set.
//!
//! Every `.json` / `.jsonl` record under the `--heldout` directory
//! (default `evals/heldout/`) is fingerprinted the same way candidate rows
//! are in [`dedup`]: all of the record's string leaves joined into one
//! normalized document, plus every `problem_id` it names. A candidate row
//! is rejected when its `problem_id` appears in the held-out set or its
//! document matches a held-out document exactly (`heldout_exact_match`),
//! or when the shingle Jaccard similarity reaches
//! [`NEAR_DUPLICATE_THRESHOLD`](crate::dedup::NEAR_DUPLICATE_THRESHOLD)
//! (`heldout_near_match`).
//!
//! The held-out set is input-only by construction: this module only reads
//! it, and nothing in the crate generates against it or tunes to it.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::{BuildError, RejectedRow, Stage, dedup, input};

use crate::notation::{MAX_STATEMENT_BYTES, Statement};

/// The loaded held-out set: fingerprints of every held-out record plus the
/// files they came from (recorded as inputs in the manifest).
#[derive(Debug)]
pub struct HeldOut {
    /// Fingerprinted held-out records, in sorted-file then line order.
    pub items: Vec<HeldOutItem>,
    /// The `.json` / `.jsonl` files the records were read from.
    pub files: Vec<PathBuf>,
}

/// One held-out record's fingerprints.
#[derive(Debug)]
pub struct HeldOutItem {
    /// File the record was read from, for rejection detail.
    pub origin: String,
    /// Every `problem_id` named anywhere in the record.
    pub problem_ids: BTreeSet<String>,
    /// Normalized-text fingerprint of all the record's string leaves.
    pub fingerprint: dedup::Fingerprint,
    /// Fingerprint of the record's `statement` field alone, when it has one.
    /// A held-out problem record carries metadata a dialogue never has, so
    /// the whole-document comparison can miss an identical statement filed
    /// under a different `problem_id`.
    pub statement: Option<dedup::Fingerprint>,
}

/// Read and fingerprint every held-out record under `dir`.
///
/// # Errors
/// [`BuildError::HeldOut`] when the directory or a record cannot be read or
/// parsed — a corrupt held-out set must fail closed, not silently shrink
/// the decontamination corpus.
pub fn load(dir: &std::path::Path) -> Result<HeldOut, BuildError> {
    let files = input::heldout_files(dir)?;
    let mut items = Vec::new();
    for file in &files {
        let records = load_file(file)?;
        if records.is_empty() {
            // A held-out file with no record looks like a truncated corpus;
            // fail closed rather than silently shrinking it.
            return Err(BuildError::heldout(file, "file contains no records"));
        }
        items.extend(records);
    }
    Ok(HeldOut { items, files })
}

/// One held-out record's text and where it sits in its file.
struct Chunk<'a> {
    /// `"line N: "` for a `.jsonl` record; empty for a whole `.json` file.
    location: String,
    text: &'a str,
}

/// Every record in one held-out file: the whole file for `.json` (one
/// record), each non-blank line for `.jsonl`.
fn load_file(file: &std::path::Path) -> Result<Vec<HeldOutItem>, BuildError> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| BuildError::heldout(file, format!("cannot read: {e}")))?;
    let chunks: Vec<Chunk<'_>> = if is_jsonl(file) {
        text.lines()
            .enumerate()
            .map(|(index, line)| Chunk {
                location: format!("line {}: ", index + 1),
                text: line,
            })
            .collect()
    } else {
        vec![Chunk {
            location: String::new(),
            text: &text,
        }]
    };
    chunks
        .into_iter()
        .filter(|chunk| !chunk.text.trim().is_empty())
        .map(|chunk| parse_record(file, &chunk))
        .collect()
}

/// Parse and fingerprint one record. A record with no `problem_id` and less
/// text than one shingle (`[]`, `{}`, `{"topic": "calculus"}`) would count
/// as a record yet decontaminate nothing, so it fails closed.
fn parse_record(file: &std::path::Path, chunk: &Chunk<'_>) -> Result<HeldOutItem, BuildError> {
    let location = &chunk.location;
    let value: serde_json::Value = serde_json::from_str(chunk.text)
        .map_err(|e| BuildError::heldout(file, format!("{location}not JSON: {e}")))?;
    let item = HeldOutItem::new(file, &value)
        .ok_or_else(|| BuildError::heldout(file, format!("{location}{STATEMENT_TOO_LONG}")))?;
    let words = item
        .fingerprint
        .document
        .split(' ')
        .filter(|w| !w.is_empty())
        .count();
    let has_statement_text = item
        .statement
        .as_ref()
        .is_some_and(|statement| !statement.document.trim().is_empty());
    if metadata_only_record(&item, has_statement_text, words) {
        return Err(BuildError::heldout(
            file,
            format!(
                "{location}record has no problem_id or statement and too little text ({words} words) to                  decontaminate against"
            ),
        ));
    }
    Ok(item)
}

fn metadata_only_record(item: &HeldOutItem, has_statement_text: bool, words: usize) -> bool {
    item.problem_ids.is_empty() && !has_statement_text && words < dedup::SHINGLE_WORDS
}

const STATEMENT_TOO_LONG: &str =
    "statement exceeds the notation comparison limit and requires separate review";

impl HeldOutItem {
    fn new(file: &std::path::Path, value: &serde_json::Value) -> Option<Self> {
        let statement = match value.get("statement").and_then(serde_json::Value::as_str) {
            Some(text) => Some(Statement::checked(text)?.fingerprint()),
            None => None,
        };
        let mut text = String::new();
        let mut problem_ids = BTreeSet::new();
        collect_strings(value, &mut text, &mut problem_ids);
        Some(Self {
            origin: file.display().to_string(),
            problem_ids,
            fingerprint: dedup::fingerprint(&text),
            statement,
        })
    }
}

/// Join every string leaf into `text` and collect `problem_id` values.
fn collect_strings(
    value: &serde_json::Value,
    text: &mut String,
    problem_ids: &mut BTreeSet<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if key == "problem_id"
                    && let serde_json::Value::String(id) = child
                {
                    problem_ids.insert(id.clone());
                }
                collect_strings(child, text, problem_ids);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_strings(item, text, problem_ids);
            }
        }
        serde_json::Value::String(s) => {
            text.push_str(s);
            text.push_str("\n\n");
        }
        _ => {}
    }
}

/// Whether `item` and the candidate both state a problem and the two
/// statements' math differs (a flipped sign, another coefficient or
/// evaluation point). Shingle similarity only sees the tokens near a change,
/// so a long prompt with one sign flipped can still score above the
/// near-match threshold; such a pair is a different problem, not a leak.
fn poses_different_math(item: &HeldOutItem, candidate: Option<&dedup::Fingerprint>) -> bool {
    match (&item.statement, candidate) {
        (Some(held), Some(candidate)) => {
            dedup::math_signature(&held.document) != dedup::math_signature(&candidate.document)
        }
        _ => false,
    }
}

/// Reject kept rows that match the held-out set; pass the rest through.
pub fn run(
    kept: Vec<dedup::Fingerprinted>,
    heldout: &HeldOut,
    rejected: &mut Vec<RejectedRow>,
) -> Vec<dedup::Fingerprinted> {
    let mut clean = Vec::new();
    for row in kept {
        if let Some((code, detail)) = contamination(&row, heldout) {
            rejected.push(row.checked.rejected(Stage::Decontamination, code, detail));
        } else {
            clean.push(row);
        }
    }
    clean
}

/// The rejection code + detail when `row` contaminates `heldout`, else
/// `None`. Exact matches (problem id or identical normalized text) are
/// checked across the whole set before near matches so the reason code is
/// deterministic.
fn contamination(row: &dedup::Fingerprinted, heldout: &HeldOut) -> Option<(&'static str, String)> {
    let problem_id = &row.checked.row.problem_id;
    if let Some(item) = heldout
        .items
        .iter()
        .find(|item| item.problem_ids.contains(problem_id))
    {
        return Some((
            "heldout_exact_match",
            format!("problem_id {problem_id:?} is held out by {}", item.origin),
        ));
    }
    let statement = match verified_statement(row) {
        Ok(statement) => statement,
        Err(()) => {
            return Some((
                "statement_notation_unverified",
                format!("{STATEMENT_TOO_LONG} ({MAX_STATEMENT_BYTES} bytes)"),
            ));
        }
    };
    exact_text_match(row, heldout, statement.as_ref())
        .or_else(|| near_text_match(row, heldout, statement.as_ref()))
}

fn verified_statement(row: &dedup::Fingerprinted) -> Result<Option<dedup::Fingerprint>, ()> {
    row.checked
        .problem
        .as_ref()
        .map(|problem| {
            Statement::checked(&problem.statement)
                .map(Statement::fingerprint)
                .ok_or(())
        })
        .transpose()
}

fn exact_text_match(
    row: &dedup::Fingerprinted,
    heldout: &HeldOut,
    statement: Option<&dedup::Fingerprint>,
) -> Option<(&'static str, String)> {
    if let Some(item) = heldout.items.iter().find(|item| {
        item.fingerprint.document == row.fingerprint.document
            && !poses_different_math(item, statement)
    }) {
        return Some((
            "heldout_exact_match",
            format!("normalized text matches {}", item.origin),
        ));
    }
    // An identical problem statement under a different `problem_id` still
    // contaminates; compare statements directly when both records have one.
    if let Some(fingerprint) = statement
        && let Some(item) = heldout.items.iter().find(|item| {
            item.statement
                .as_ref()
                .is_some_and(|s| s.document == fingerprint.document)
        })
    {
        return Some((
            "heldout_exact_match",
            format!("problem statement matches {}", item.origin),
        ));
    }
    None
}

fn near_text_match(
    row: &dedup::Fingerprinted,
    heldout: &HeldOut,
    statement: Option<&dedup::Fingerprint>,
) -> Option<(&'static str, String)> {
    heldout
        .items
        .iter()
        .filter(|item| !poses_different_math(item, statement))
        .map(|item| {
            let mut similarity =
                dedup::jaccard(&item.fingerprint.shingles, &row.fingerprint.shingles);
            if let (Some(held), Some(candidate)) = (&item.statement, statement) {
                similarity = similarity.max(dedup::jaccard(&held.shingles, &candidate.shingles));
            }
            (item, similarity)
        })
        .filter(|(_, similarity)| *similarity >= dedup::NEAR_DUPLICATE_THRESHOLD)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(item, similarity)| {
            (
                "heldout_near_match",
                format!(
                    "{similarity:.3} similar to {} (threshold {})",
                    item.origin,
                    dedup::NEAR_DUPLICATE_THRESHOLD
                ),
            )
        })
}

fn is_jsonl(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jsonl"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::CheckedRow;
    use tutor_schema::{DialogueRow, Problem};

    fn statement_fingerprint(text: &str) -> dedup::Fingerprint {
        Statement::checked(text).unwrap().fingerprint()
    }

    const GOLD_CONFIRM: &str = include_str!("../../../datasets/gold/gold-confirmation.json");
    const PROBLEM: &str = include_str!("../../tutor-schema/tests/fixtures/problem.json");

    /// A candidate row grounded in the fixture problem.
    fn candidate() -> dedup::Fingerprinted {
        let row = DialogueRow::from_json(GOLD_CONFIRM).unwrap();
        let problem = Problem::from_json(PROBLEM).unwrap();
        let checked = CheckedRow {
            file: PathBuf::from("rows.jsonl"),
            line: None,
            row,
            raw: serde_json::Value::Null,
            problem: Some(problem),
        };
        let fingerprint = dedup::fingerprint(&dedup::document(&checked));
        dedup::Fingerprinted {
            checked,
            fingerprint,
        }
    }

    fn heldout_with(value: serde_json::Value) -> HeldOut {
        HeldOut {
            items: vec![HeldOutItem::new(std::path::Path::new("heldout.json"), &value).unwrap()],
            files: vec![],
        }
    }

    #[test]
    fn identical_statement_under_different_id_contaminates() {
        let row = candidate();
        let statement = &row.checked.problem.as_ref().unwrap().statement;
        // The whole dialogue document barely overlaps a problem record's
        // metadata, so only the statement-level check can catch this.
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "different-id",
            "statement": statement,
            "generator": {"name": "other", "version": 1}
        }));
        let (code, _) = contamination(&row, &heldout).expect("statement leak is flagged");
        assert_eq!(code, "heldout_exact_match");
    }

    #[test]
    fn a_sign_flipped_statement_does_not_contaminate() {
        let row = candidate();
        let statement = &row.checked.problem.as_ref().unwrap().statement;
        // `3x^2 + 2x + 5` is a different problem (f'(2) = 14, not 10); it
        // must clear both the exact and the near statement checks.
        let flipped = statement.replace("- 2x", "+ 2x");
        assert_ne!(&flipped, statement);
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "different-id",
            "statement": flipped,
        }));
        assert_eq!(contamination(&row, &heldout), None);
    }

    #[test]
    fn placeholder_heldout_records_fail_closed() {
        let dir =
            std::env::temp_dir().join(format!("tutor-build-placeholder-{}", std::process::id()));
        for (name, text) in [
            ("empty-array.json", "[]"),
            ("empty-object.jsonl", "{}\n"),
            ("metadata-only.json", r#"{"topic": "calculus"}"#),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), text).unwrap();
            assert!(
                matches!(load(&dir), Err(BuildError::HeldOut { .. })),
                "{name} must not pass as a held-out record"
            );
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_long_sign_flipped_statement_does_not_near_match() {
        let row = candidate();
        let statement = row.checked.problem.as_ref().unwrap().statement.clone();
        // Pad both statements with the same long prose so one flipped sign
        // leaves most shingles shared.
        let prose = " Show every step of your work, state which differentiation rule \
                     you apply at each step, and simplify the result fully before \
                     substituting the evaluation point into the derivative.";
        let mut long_row = row;
        long_row.checked.problem.as_mut().unwrap().statement = format!("{statement}{prose}");
        let flipped = format!("{}{prose}", statement.replace("- 2x", "+ 2x"));
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "different-id",
            "statement": flipped,
        }));
        assert_eq!(contamination(&long_row, &heldout), None);
    }

    #[test]
    fn unicode_operator_glyphs_still_match() {
        let row = candidate();
        let statement = &row.checked.problem.as_ref().unwrap().statement;
        let unicode = statement.replace('-', "\u{2212}").replace('\'', "\u{2032}");
        assert_ne!(&unicode, statement);
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "different-id",
            "statement": unicode,
        }));
        let (code, _) = contamination(&row, &heldout).expect("same problem in Unicode notation");
        assert_eq!(code, "heldout_exact_match");
    }

    #[test]
    fn grouped_coefficient_normalization_preserves_identifiers() {
        let expected = dedup::fingerprint_statement("f2(x) + 42*(x - 1) + 3*(x + 1)");
        for statement in [
            "f2(x) + 42(x - 1) + 3(x + 1)",
            "f2(x) + 42 (x - 1) + 3 (x + 1)",
            "f2(x) + 42[x - 1] + 3[x + 1]",
            "f2(x) + 42 * (x - 1) + 3 * (x + 1)",
        ] {
            assert_eq!(statement_fingerprint(statement).document, expected.document);
        }
    }

    #[test]
    fn grouped_coefficient_spellings_match_the_frozen_chain_prompt() {
        let chain = frozen_derivative_prompt("derivative-readiness-v1/chain");
        let statement = chain["statement"].as_str().unwrap();
        let explicit = statement.replace("4(4 - 3t)^3", "4*(4 - 3t)^3");
        assert_ne!(explicit, statement);
        let bracketed = statement.replace("4(4 - 3t)", "4[4 - 3t]");
        let ungrouped_base = statement.replace("(4 - 3t)^4", "4 - 3t^4");
        let grouped_literal_exponent = statement.replace("(4 - 3t)^4", "(4 - 3t)^(4)");
        let heldout = heldout_with(chain);

        let mut row = candidate();
        for (variant, expected) in [
            (explicit.clone(), Some("heldout_exact_match")),
            (bracketed, Some("heldout_exact_match")),
            (format!("Briefly: {explicit}"), Some("heldout_near_match")),
            (
                format!("{explicit} (Show your work.)"),
                Some("heldout_near_match"),
            ),
            (
                format!("Question 1 (2 points): {explicit}"),
                Some("heldout_near_match"),
            ),
            (explicit.replace("4*(4 - 3t)", "5*(4 - 3t)"), None),
            (explicit.replace("4*(4 - 3t)", "4*(4 + 3t)"), None),
            (explicit.replace("4*(4 - 3t)^3", "4*4 - 3t^3"), None),
            (ungrouped_base, None),
            (grouped_literal_exponent, Some("heldout_near_match")),
        ] {
            row.checked.problem.as_mut().unwrap().statement = variant;
            row.fingerprint = dedup::fingerprint(&dedup::document(&row.checked));
            assert_eq!(
                contamination(&row, &heldout).map(|(code, _)| code),
                expected
            );
        }
    }

    #[test]
    fn frozen_chain_accepts_equivalent_grouping_and_glyphs_as_duplicates() {
        check_frozen_variants(
            "chain",
            "4(4 - 3t)^3",
            &[
                "4((4 - 3t)^3)",
                "4(((4 - 3t))^3)",
                "(4)(4 - 3t)^3",
                "4((4) - 3t)^3",
                "4(4 \u{2013} 3t)^3",
                "4(4 \u{ff0d} 3t)^3",
                "4\u{00d7}(4 \u{2212} 3t)^3",
                "4\u{ff08}4 - 3t\u{ff09}^3",
                "4\u{ff08}4 \u{2013} 3t\u{ff09}^3",
                "4\u{ff3b}4 - 3t\u{ff3d}^3",
                "4{4 - 3t}^3",
                "**4* (4 - 3t)^3**",
                r"4\,(4 - 3t)^3",
                r"4 \, (4 - 3t)^3",
                "4\u{ff5b}4 - 3t\u{ff5d}^3",
            ],
            true,
        );
    }

    #[test]
    fn ordinary_math_formatting_preserves_statement_fingerprints() {
        for (plain, formatted) in [
            ("Compute 4*(12).", "Compute 4(12)."),
            ("Compute 4(4 - 3t)^3.", "Compute 4( **4 - 3t** )^3."),
            ("Compute 4(4 - 3t)^3.", "Compute 4(*4 - 3t*)^3."),
            ("Compute 4(4 - 3t)^3.", "Compute **4**(4 - 3t)^3."),
            ("Compute 4(4 - 3t)^3.", "Compute _4_(4 - 3t)^3."),
            ("Compute 4(4 - 3t)^3.", "Compute __4__(4 - 3t)^3."),
            ("Compute 4(4 - 3t)^3.", "Compute \u{60}4\u{60}(4 - 3t)^3."),
            ("Compute 4(4 - 3t)^3.", "Compute **4* (4 - 3t)^3**."),
            ("Compute 4(sin(x+1)).", "Compute 4(sin (x+1))."),
            ("Compute f2(x) at 1.", "Compute \u{60}f2\u{60}(x) at 1."),
        ] {
            assert_eq!(
                statement_fingerprint(plain).document,
                statement_fingerprint(formatted).document,
                "{plain} vs {formatted}"
            );
        }
    }

    #[test]
    fn whole_decimal_coefficients_match_the_frozen_chain_prompt() {
        check_frozen_variants(
            "chain",
            "4(4 - 3t)^3",
            &[
                "4.0(4 - 3t)^3",
                "4.000*(4 - 3t)^3",
                "4.0 \u{00d7} (4 - 3t)^3",
                "4.0 \u{22c5} (4 - 3t)^3",
                "4.0\u{2062}(4 - 3t)^3",
            ],
            true,
        );
        check_frozen_variants(
            "chain",
            "4(4 - 3t)^3",
            &["4.5(4 - 3t)^3", "4.01(4 - 3t)^3"],
            false,
        );
        check_expression_overlap("4.5(x+1)", "5.5(x+1)", false);
        check_expression_overlap("(3.5x)^2", "3.5x^2", false);
    }

    #[test]
    fn whole_decimal_evaluation_points_match_without_changing_the_value() {
        check_frozen_variants("chain", "t = 1 using", &["t = 1.00 using"], true);
        check_frozen_variants("chain", "t = 1 using", &["t = 1.01 using"], false);
    }

    #[test]
    fn derivative_primes_are_retained_in_mathematical_groups() {
        assert_eq!(
            statement_fingerprint("4(f'(x)+1)").document,
            statement_fingerprint("4*(f'(x)+1)").document
        );
        check_expression_overlap("4(f'(x)+1)", "4(f(x)+1)", false);
    }

    #[test]
    fn nested_emphasis_matches_but_code_span_contents_stay_literal() {
        check_frozen_variants(
            "chain",
            "using only 4(4 - 3t)^3.",
            &["using __only *4(4 - 3t)^3*.__"],
            true,
        );
    }

    #[test]
    fn explicit_invisible_multiplication_matches_the_frozen_chain_prompt() {
        check_frozen_variants("chain", "4(4 - 3t)^3", &["4\u{2062}(4 - 3t)^3"], true);
    }

    #[test]
    fn a_single_numeric_square_root_matches_the_frozen_implicit_prompt() {
        check_frozen_variants("implicit", "sqrt(5)", &["sqrt 5", "sqrt  5"], true);
        check_frozen_variants("implicit", "sqrt(5)", &["sqrt 6", "sqrt(5 + 1)"], false);
        check_expression_overlap("sqrt(5 + 1)", "sqrt 5 + 1", false);
        check_expression_overlap("sqrt(5^2)", "sqrt 5^2", false);
    }

    #[test]
    fn grouped_radicals_match_without_erasing_the_function_or_its_scope() {
        check_frozen_variants(
            "implicit",
            "sqrt(5)",
            &["\u{221a}(5)", "\u{221a} [5]"],
            true,
        );
        check_frozen_variants(
            "implicit",
            "sqrt(5)",
            &["\u{221a}(6)", "5", "\u{221a}5"],
            false,
        );
        assert_eq!(
            statement_fingerprint("sqrt(x+1)").document,
            statement_fingerprint("\u{221a}(x+1)").document
        );
        check_expression_overlap("sqrt(x+1)", "\u{221a}(x)+1", false);
    }

    #[test]
    fn single_prose_word_emphasis_after_a_number_matches() {
        check_frozen_variants(
            "definition-limit",
            "h = 0 is excluded",
            &["h = 0 *is* excluded"],
            true,
        );
    }

    #[test]
    fn underscore_emphasis_matches_the_frozen_chain_prompt() {
        check_frozen_variants("chain", "4(4 - 3t)^3", &["_4_(4 - 3t)^3"], true);
    }

    #[test]
    fn preserves_multiplication_and_identifier_boundaries() {
        for (explicit, different) in [
            ("Compute 4 *x + y* (z).", "Compute 4x + y (z)."),
            ("Compute f2(x) at 1.", "Compute 2(x) at 1."),
            ("Compute f_2(x) at 1.", "Compute f_3(x) at 1."),
            ("Compute 4*(12).", "Compute 4*(13)."),
            ("Compute 4(sin(x+1)).", "Compute 4(sin(x)+1)."),
        ] {
            assert_ne!(
                statement_fingerprint(explicit).document,
                statement_fingerprint(different).document
            );
        }
    }

    #[test]
    fn prose_emphasis_after_a_number_matches_the_frozen_chain_prompt() {
        check_frozen_variants("chain", "t = 1 using only", &["t = 1 *using only*"], true);
    }

    #[test]
    fn prose_function_names_do_not_change_the_frozen_math() {
        check_frozen_variants(
            "chain",
            "compute r'(1).",
            &["compute r'(1). (See the log (optional).)"],
            true,
        );
    }

    #[test]
    fn parenthetical_prose_can_start_with_a_number_or_single_letter() {
        for note in [
            "a note explains the use of 4(4 - 3t)^3",
            "2 points are awarded for explaining 4(4 - 3t)^3",
        ] {
            let plain = format!("The student sets t = 1. {note}.");
            let grouped = format!("The student sets t = 1 ({note}).");
            let plain = statement_fingerprint(&plain);
            let grouped = statement_fingerprint(&grouped);
            assert_eq!(
                dedup::math_signature(&plain.document),
                dedup::math_signature(&grouped.document)
            );
            assert_eq!(plain.shingles, grouped.shingles);
        }
    }

    #[test]
    fn a_bracketed_number_at_sentence_end_retains_arithmetic_meaning() {
        check_frozen_variants("chain", "4(4 - 3t)^3.", &["4(4 - 3t)^3 [2]."], false);
    }

    #[test]
    fn standalone_citations_match_the_frozen_chain_prompt() {
        check_frozen_variants(
            "chain",
            "t = 1 using",
            &[
                "t = 1 [1] using",
                "t = 1 [12] using",
                "t = 1 \u{ff3b}1\u{ff3d} using",
            ],
            true,
        );
        check_frozen_variants(
            "chain",
            "t = 1 using",
            &[
                "t = 1[2] using",
                "t = 1 [2] + 1 using",
                "t = 1 [2t] using",
                "t = 1\u{ff3b}2\u{ff3d} using",
            ],
            false,
        );
    }

    #[test]
    fn parenthetical_prose_with_math_matches_the_frozen_chain_prompt() {
        check_frozen_variants(
            "chain",
            "t = 1 using only 4(4 - 3t)^3",
            &["t = 1 (using only 4(4 - 3t)^3)"],
            true,
        );
    }

    #[test]
    fn unary_sign_grouping_matches_the_frozen_limit_prompt() {
        check_frozen_variants("definition-limit", "-2x^2", &["-(2x^2)"], true);
        check_frozen_variants("definition-limit", "-2x^2", &["-(2x)^2"], false);
    }

    #[test]
    fn frozen_secant_distinguishes_notation_from_changed_math() {
        check_frozen_variants("definition-secant", "-29/4", &["(-29)/4", "(-29/4)"], true);
        check_frozen_variants("definition-secant", "-29/4", &["29/4", "-(29/4)^2"], false);
        check_frozen_variants("definition-secant", "3x^2", &["(3x)^2"], false);
        check_frozen_variants(
            "definition-secant",
            "3x^2 - 2x + 5",
            &["(3x^2 - 2x) + 5", "3x^2 - (2x) + 5"],
            true,
        );
        check_frozen_variants(
            "definition-secant",
            "3x^2 - 2x + 5",
            &["3x^2 - (2x + 5)"],
            false,
        );
        check_frozen_variants(
            "definition-secant",
            "determine the exact derivative.",
            &["determine the exact derivative. (Show your work.)"],
            true,
        );
    }

    fn check_frozen_variants(item: &str, original: &str, variants: &[&str], overlaps: bool) {
        let frozen = frozen_derivative_prompt(&format!("derivative-readiness-v1/{item}"));
        let statement = frozen["statement"].as_str().unwrap().to_owned();
        let heldout = heldout_with(frozen);
        for variant in variants {
            let mut row = candidate();
            let replacement = statement.replace(original, variant);
            assert_ne!(replacement, statement);
            row.checked.problem.as_mut().unwrap().statement = replacement;
            row.fingerprint = dedup::fingerprint(&dedup::document(&row.checked));
            assert_eq!(
                contamination(&row, &heldout).is_some(),
                overlaps,
                "{item}: {variant}"
            );
        }
    }

    #[test]
    fn adjacent_factors_match_the_frozen_product_prompt() {
        let product = frozen_derivative_prompt("derivative-readiness-v1/product");
        let statement = product["statement"].as_str().unwrap();
        let heldout = heldout_with(product.clone());
        for operator in ["*", " "] {
            let variant = statement.replace(")(x^3 + 2)", &format!("){operator}(x^3 + 2)"));
            assert_ne!(variant, statement);
            let mut row = candidate();
            row.checked.problem.as_mut().unwrap().statement = variant;
            row.fingerprint = dedup::fingerprint(&dedup::document(&row.checked));
            assert_eq!(
                contamination(&row, &heldout).map(|(code, _)| code),
                Some("heldout_exact_match")
            );
        }
    }

    #[test]
    fn braced_exponents_match_the_frozen_power_prompt() {
        check_frozen_variants(
            "power-choice",
            "^(x-1)",
            &["^{x-1}", "^ {x-1}", "^{{x-1}}"],
            true,
        );
    }

    #[test]
    fn standard_function_calls_preserve_argument_scope_and_names() {
        check_expression_overlap("sin(x+1)^2", "(sin(x+1))^2", true);
        check_expression_overlap("4(sin(x+1))", "4(sin(x)+1)", false);
        check_expression_overlap("4(sin(x+1))", "4(cos(x+1))", false);
    }

    #[test]
    fn a_regrouped_sum_matches_the_held_out_statement() {
        check_expression_overlap("x^3 + x^2 + x", "x^3 + (x^2 + x)", true);
    }

    #[test]
    fn a_signed_exponent_matches_the_held_out_statement() {
        check_expression_overlap("x^(-2)", "x^-2", true);
    }

    #[test]
    fn standard_function_names_match_regardless_of_ascii_case() {
        check_frozen_variants("implicit", "sqrt(5)", &["SQRT 5"], true);
        let first = statement_fingerprint("Differentiate 4(sin(x+1)).");
        let second = statement_fingerprint("Differentiate 4(SIN(x+1)).");
        assert_eq!(first.document, second.document);
        check_expression_overlap("4(SIN(x+1))", "4(COS(x+1))", false);
    }

    #[test]
    fn wrapped_emphasis_and_single_prose_words_match_the_frozen_chain_prompt() {
        check_frozen_variants("chain", "4(4 - 3t)^3", &["**4(4 -\n3t)^3**"], true);
        check_frozen_variants("chain", "t = 1 using only", &["t = 1 *using* only"], true);
    }

    #[test]
    fn unary_grouping_preserves_power_and_product_scope() {
        check_expression_overlap("-(x^-2)", "-x^-2", true);
        check_expression_overlap("(-x)^2", "-x^2", false);
        check_expression_overlap("x^(-(2*x))", "x^-2*x", false);
    }

    #[test]
    fn coefficients_match_but_power_bases_and_division_stay_distinct() {
        check_frozen_variants("definition-secant", "3x^2", &["3 * x^2"], true);
        check_frozen_variants("definition-secant", "3x^2", &["(3x)^2"], false);
        for (explicit, ambiguous) in [("1/-3 * x", "1/-3x"), ("y^-3 * x", "y^-3x")] {
            assert_ne!(
                statement_fingerprint(explicit).document,
                statement_fingerprint(ambiguous).document,
            );
        }
    }

    #[test]
    fn derivative_argument_grouping_changes_the_posed_math() {
        check_expression_overlap("g'(x+1)", "g'(x)+1", false);
        check_expression_overlap("g''(x+1)", "g''(x)+1", false);
        assert_eq!(
            statement_fingerprint("g'(x+1)").document,
            statement_fingerprint("g\u{2032} (x + 1)").document
        );
    }

    #[test]
    fn decimal_juxtaposed_coefficients_preserve_value_and_scope() {
        check_frozen_variants("definition-secant", "3x^2", &["3.0x^2", "3.00 * x^2"], true);
        check_frozen_variants("definition-secant", "3x^2", &["3.01x^2", "(3.0x)^2"], false);
        for token in ["3.0e2", "3.0xy"] {
            assert!(
                statement_fingerprint(&format!("Differentiate {token}."))
                    .document
                    .ends_with(token)
            );
        }
    }

    #[test]
    fn handwritten_gold_uses_the_student_request_to_keep_distinct_math() {
        let make = |id: &str, negative: bool| {
            let mut checked = candidate().checked;
            checked.problem = None;
            checked.row.row_id = id.to_owned();
            checked.row.problem_id = format!("gold-{id}");
            checked.row.turns.last_mut().unwrap().content.push_str(concat!(
                " When checking your work, start by writing the derivative as a function. ",
                "Then substitute the requested input. Squaring a positive number and squaring ",
                "its opposite gives the same value. The question still specifies which point to use."
            ));
            if negative {
                for turn in &mut checked.row.turns {
                    turn.content = turn
                        .content
                        .replace("f\u{2032}(2)", "f\u{2032}(-2)")
                        .replace("3\u{00b7}2\u{00b2}", "3\u{00b7}(-2)\u{00b2}");
                }
            }
            dedup::fingerprinted(checked)
        };
        let positive = make("positive", false);
        let negative = make("negative", true);
        let duplicate = make("positive-copy", false);
        assert!(
            dedup::jaccard(
                &positive.fingerprint.shingles,
                &negative.fingerprint.shingles
            ) >= dedup::NEAR_DUPLICATE_THRESHOLD
        );
        let mut rejected = Vec::new();
        let kept = dedup::run(vec![positive, negative, duplicate], &mut rejected);
        let ids: Vec<_> = kept
            .iter()
            .map(|row| row.checked.row.row_id.as_str())
            .collect();
        assert_eq!(ids, ["positive", "negative"]);
        assert_eq!(rejected.len(), 1);
        assert_eq!(rejected[0].row_id.as_deref(), Some("positive-copy"));
    }

    #[test]
    fn a_named_functions_argument_boundary_changes_the_problem() {
        check_expression_overlap("g(x+1)", "g(x)+1", false);
        assert_eq!(
            statement_fingerprint("g(x+1)").document,
            statement_fingerprint("g (x + 1)").document
        );
    }

    #[test]
    fn dialogue_turns_and_held_out_fields_do_not_join_as_factors() {
        let heldout = heldout_with(serde_json::json!({
            "a": "Set x = 2",
            "b": "(3 + 4) is the next expression"
        }));
        assert_eq!(
            heldout.items[0].fingerprint.document,
            "set x = 2 3 + 4 is the next expression"
        );
        let mut row = candidate().checked;
        row.row.turns[0].content = "Set x = 2".into();
        row.row.turns[0].role = tutor_schema::Role::Student;
        row.row.turns[1].content = "(3 + 4) is the next expression".into();
        let without_period = dedup::fingerprint(&dedup::document(&row));
        row.row.turns[0].content.push('.');
        assert_eq!(
            without_period.document,
            dedup::fingerprinted(row).fingerprint.document
        );
        assert_eq!(
            statement_fingerprint("Find 2\n(3 + 4).").document,
            statement_fingerprint("Find 2(3 + 4).").document,
        );
    }

    #[test]
    fn dialogue_dedup_ignores_prose_contractions_but_checks_verified_math() {
        let make_row = |id: &str, form: &str, opening: &str| {
            let mut checked = candidate().checked;
            checked.row.row_id = id.to_owned();
            checked.row.problem_id = id.to_owned();
            checked.problem.as_mut().unwrap().statement =
                format!("Differentiate f(x) = {form} at x = 2.");
            let mut turns = checked
                .row
                .turns
                .iter_mut()
                .filter(|turn| turn.role != tutor_schema::Role::System);
            turns.next().unwrap().content = "What rule do I use here?".into();
            turns.next().unwrap().content = format!(
                "{opening} Start by identifying the outer power and the inner expression. \
                 Differentiate each part separately before combining the factors. \
                 Substitute the requested point after writing the symbolic derivative. \
                 Read the original expression one more time to check the placement of the \
                 exponent and the sign of the coefficient. Compare your result with the slope \
                 you would estimate from a pair of nearby points."
            );
            dedup::fingerprinted(checked)
        };

        let plain = make_row("plain", "4(x + 1)^3", "Do not skip the chain rule.");
        let invisible = make_row(
            "invisible",
            "4\u{2062}(x + 1)^3",
            "Do not skip the chain rule.",
        );
        let contraction = make_row("contraction", "4(x + 1)^3", "Don't skip the chain rule.");
        let different = make_row("different", "5(x + 1)^3", "Do not skip the chain rule.");
        assert_eq!(plain.fingerprint.document, invisible.fingerprint.document);
        for candidate in [&contraction, &different] {
            assert!(
                dedup::jaccard(&plain.fingerprint.shingles, &candidate.fingerprint.shingles)
                    >= dedup::NEAR_DUPLICATE_THRESHOLD
            );
        }
        let mut rejected = Vec::new();
        let kept = dedup::run(
            vec![plain, invisible, contraction, different],
            &mut rejected,
        );
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1].checked.row.row_id, "different");
        assert_eq!(
            rejected
                .iter()
                .map(|row| row.code.as_str())
                .collect::<Vec<_>>(),
            ["exact_duplicate", "near_duplicate"]
        );
    }

    #[test]
    fn oversized_statements_require_review_before_notation_processing() {
        let statement = "4(".repeat(MAX_STATEMENT_BYTES / 2 + 1);
        let file = PathBuf::from("oversized.json");
        assert!(HeldOutItem::new(&file, &serde_json::json!({"statement": statement})).is_none());
        let heldout = heldout_with(serde_json::json!({"statement": "Compute f'(2)."}));
        let mut row = candidate().checked;
        row.problem.as_mut().unwrap().statement = statement;
        let row = dedup::fingerprinted(row);
        assert_eq!(
            contamination(&row, &heldout).map(|(code, _)| code),
            Some("statement_notation_unverified")
        );
    }

    #[test]
    fn nested_signed_product_stays_inside_the_exponent() {
        check_expression_overlap("x^(-(2*x))", "x^(-2*x)", true);
        check_expression_overlap("x^(-(2*x))", "x^-2*x", false);
        check_expression_overlap("x^(-((2*x)))", "x^-2*x", false);
    }

    fn check_expression_overlap(original: &str, variant: &str, overlaps: bool) {
        let statement = format!(
            "Differentiate f(x) = {original} at x = 2 and explain each step of your calculation."
        );
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "heldout-sum",
            "statement": statement,
        }));
        let mut row = candidate();
        row.checked.problem.as_mut().unwrap().statement = statement.replace(original, variant);
        row.fingerprint = dedup::fingerprint(&dedup::document(&row.checked));
        assert_eq!(
            contamination(&row, &heldout).map(|(code, _)| code),
            overlaps.then_some("heldout_near_match"),
            "{original} vs {variant}"
        );
    }

    #[test]
    fn ungrouped_exponent_differs_from_the_frozen_power_prompt() {
        let power = frozen_derivative_prompt("derivative-readiness-v1/power-choice");
        let statement = power["statement"].as_str().unwrap();
        let variant = statement.replace("^(x-1)", "^x-1");
        assert_ne!(variant, statement);
        let mut row = candidate();
        row.checked.problem.as_mut().unwrap().statement = variant;
        row.fingerprint = dedup::fingerprint(&dedup::document(&row.checked));
        assert_eq!(contamination(&row, &heldout_with(power)), None);
    }

    fn frozen_derivative_prompt(id: &str) -> serde_json::Value {
        include_str!("../../../evals/heldout/derivative-readiness-v1.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|item| item["problem_id"] == id)
            .unwrap()
    }

    #[test]
    fn unrelated_record_does_not_contaminate() {
        let row = candidate();
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "different-id",
            "statement": "Prove that the sum of angles in a triangle is 180 degrees."
        }));
        assert!(contamination(&row, &heldout).is_none());
    }

    #[test]
    fn collect_strings_gathers_leaves_and_problem_ids() {
        let value = serde_json::json!({
            "problem_id": "p-1",
            "statement": "Compute f'(2).",
            "turns": [{"content": "hello"}],
            "nested": {"problem_id": "p-2"}
        });
        let mut text = String::new();
        let mut ids = BTreeSet::new();
        collect_strings(&value, &mut text, &mut ids);
        assert!(text.contains("Compute f'(2).") && text.contains("hello"));
        assert!(ids.contains("p-1") && ids.contains("p-2"));
    }
}

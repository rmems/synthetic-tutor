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
    let item = HeldOutItem::new(file, &value);
    let words = item
        .fingerprint
        .document
        .split(' ')
        .filter(|w| !w.is_empty())
        .count();
    let has_statement_text = item
        .statement
        .as_ref()
        .is_some_and(|statement| !dedup::grouping_projection(&statement.document).is_empty());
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

impl HeldOutItem {
    fn new(file: &std::path::Path, value: &serde_json::Value) -> Self {
        let mut text = String::new();
        let mut problem_ids = BTreeSet::new();
        collect_strings(value, &mut text, &mut problem_ids);
        Self {
            origin: file.display().to_string(),
            problem_ids,
            fingerprint: dedup::fingerprint(&text),
            statement: value
                .get("statement")
                .and_then(serde_json::Value::as_str)
                .map(dedup::statement_fingerprint),
        }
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
            text.push(' ');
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
    let statement = row
        .checked
        .problem
        .as_ref()
        .map(|problem| dedup::statement_fingerprint(&problem.statement));
    exact_text_match(row, heldout, statement.as_ref())
        .or_else(|| near_text_match(row, heldout, statement.as_ref()))
        .or_else(|| grouping_review(heldout, statement.as_ref()))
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
    // A held-out statement can match even if the problem ID and dialogue differ.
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

// A grouping change may be formatting or may change the expression. Check
// for near copies with the same remaining math without asserting equivalence.
fn grouping_review(
    heldout: &HeldOut,
    candidate: Option<&dedup::Fingerprint>,
) -> Option<(&'static str, String)> {
    let candidate = candidate?;
    let projected = dedup::grouping_projection(&candidate.document);
    let item = heldout.items.iter().find(|item| {
        item.statement
            .as_ref()
            .is_some_and(|held| grouping_needs_review(held, candidate, &projected))
    })?;
    Some((
        "heldout_notation_unverified",
        format!(
            "similar statement with different grouping from {}",
            item.origin
        ),
    ))
}

fn grouping_needs_review(
    held: &dedup::Fingerprint,
    candidate: &dedup::Fingerprint,
    projected_candidate: &str,
) -> bool {
    if dedup::jaccard(&held.shingles, &candidate.shingles) < dedup::NEAR_DUPLICATE_THRESHOLD {
        return false;
    }
    let projected_held = dedup::grouping_projection(&held.document);
    // Identical non-group tokens suffice for a hold. Delimiters themselves
    // can change which tokens the call heuristic recognizes.
    if projected_held == projected_candidate && held.document != candidate.document {
        return true;
    }
    if dedup::call_labels(&held.document) != dedup::call_labels(&candidate.document) {
        return false;
    }
    dedup::math_signature(&held.document) != dedup::math_signature(&candidate.document)
        && dedup::math_signature(&projected_held) == dedup::math_signature(projected_candidate)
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
            items: vec![HeldOutItem::new(
                std::path::Path::new("heldout.json"),
                &value,
            )],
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

    fn compare_statements(held: &str, candidate_text: &str) -> Option<String> {
        let heldout = heldout_with(serde_json::json!({
            "problem_id": "invented-heldout",
            "statement": held,
        }));
        let mut checked = candidate().checked;
        checked.problem.as_mut().unwrap().statement = candidate_text.into();
        let row = dedup::fingerprinted(checked);
        let mut rejected = Vec::new();
        run(vec![row], &heldout, &mut rejected);
        rejected.pop().map(|row| row.code)
    }

    #[test]
    fn leading_decimal_point_changes_the_evaluation_point() {
        let at_one = "Differentiate the cubic f(x) = x^3 and evaluate its derivative at x = 1.";
        let at_tenth = at_one.replace("x = 1", "x = .1");
        assert_eq!(compare_statements(at_one, &at_tenth), None);
        assert_eq!(
            compare_statements(&at_tenth.replace(".1", "0.1"), &at_tenth).as_deref(),
            Some("heldout_exact_match")
        );
    }

    #[test]
    fn numeric_grouped_products_match_without_erasing_the_power_base() {
        let prompt = "Differentiate the function r(x) = 4(x + 1)^3, then explain how the exponent and the coefficient contribute to the derivative.";
        for spelling in ["4 * (x + 1)^3", "4 \u{00d7} (x + 1)^3"] {
            let candidate = prompt.replace("4(x + 1)^3", spelling);
            assert_eq!(
                compare_statements(prompt, &candidate).as_deref(),
                Some("heldout_exact_match")
            );
        }
        assert_eq!(
            compare_statements(prompt, &prompt.replace("4(x + 1)^3", "4*x + 1^3")),
            None
        );
    }

    #[test]
    fn possible_function_calls_are_not_canonicalized_as_multiplication() {
        let prompt = "Differentiate the function g(x + 1) and explain how the argument changes before evaluating the result.";
        assert_eq!(
            compare_statements(prompt, &prompt.replace("g(x + 1)", "g * (x + 1)")),
            None
        );
        assert_eq!(
            compare_statements(prompt, &prompt.replace("g(x + 1)", "g(x) + 1")).as_deref(),
            Some("heldout_notation_unverified")
        );
    }

    #[test]
    fn delimiter_only_edits_require_review_instead_of_claiming_equivalence() {
        for (held, candidate) in [
            (
                "Find the derivative of 4(sin(x) + 1)^3.",
                "Find the derivative of 4 sin(x) + 1^3.",
            ),
            (
                "Find the derivative of 4(x + 1)^3.",
                "Find the derivative of 4[x + 1]^3.",
            ),
            (
                "Find the derivative of x^3.",
                "Find the derivative of (x^3).",
            ),
            (
                "Find the derivative of (xy + 1)^2.",
                "Find the derivative of xy + 1^2.",
            ),
        ] {
            assert_eq!(
                compare_statements(held, candidate).as_deref(),
                Some("heldout_notation_unverified")
            );
        }
    }

    #[test]
    fn grouping_and_prose_edits_still_require_review() {
        let prompt = "Differentiate f(x) = x^3 at x = 1, explain the rule that applies, and show the steps you used to obtain the simplified result.";
        let redundant = prompt
            .replace("x^3", "(x^3)")
            .replace("simplified result", "simplified answer");
        assert_eq!(
            compare_statements(prompt, &redundant).as_deref(),
            Some("heldout_notation_unverified")
        );
        let distinct = redundant.replace("x = 1", "x = 2");
        assert_eq!(compare_statements(prompt, &distinct), None);
    }

    #[test]
    fn numeric_square_bracket_factors_match_in_both_spellings() {
        let prompt = "Differentiate the function r(x) = 4[x + 1]^3, then explain how its coefficient affects the derivative.";
        let explicit = prompt.replace("4[", "4 * [");
        assert_eq!(
            compare_statements(prompt, &explicit).as_deref(),
            Some("heldout_exact_match")
        );
    }

    #[test]
    fn group_delimiters_alone_are_not_a_usable_held_out_statement() {
        let chunk = Chunk {
            location: String::new(),
            text: r#"{"statement":"() []"}"#,
        };
        assert!(parse_record(std::path::Path::new("empty-statement.json"), &chunk).is_err());
    }

    #[test]
    fn prose_evaluation_points_and_function_names_distinguish_problems() {
        let prompt = "Use the derivative definition to find f(2) for the named function and explain how to evaluate the resulting derivative at 1 with the steps in order.";
        assert_eq!(
            compare_statements(prompt, &prompt.replace("at 1", "at .1")),
            None
        );
        assert_eq!(
            compare_statements(prompt, &prompt.replace("f(2)", "g(2)")),
            None
        );
        assert_eq!(
            compare_statements(prompt, &prompt.replace("at 1", "at -1")),
            None
        );
        assert_eq!(
            compare_statements(
                &prompt.replace("at 1", "at .1"),
                &prompt.replace("at 1", "at 0.1")
            )
            .as_deref(),
            Some("heldout_exact_match")
        );
    }

    #[test]
    fn prose_parentheses_receive_review_when_other_math_agrees() {
        let prompt = "Differentiate f(x) = x^3 at x = 1 and explain which factor was missed. Then write the simplified result and explain each step in order. Show how the power rule applies and identify where the requested evaluation point enters the calculation.";
        let edited = prompt.replace("explain which", "explain (briefly) which");
        assert_eq!(
            compare_statements(prompt, &edited).as_deref(),
            Some("heldout_notation_unverified")
        );
        assert_eq!(
            compare_statements(prompt, &edited.replace("at x = 1", "at x = .1")),
            None
        );
    }

    #[test]
    fn nested_bracketed_products_match_without_treating_citations_as_factors() {
        for factor in ["[sin(x) + 1]^3", "[(x+1)^2]", "[-x + 2]"] {
            let held = format!("Find the derivative of 4{factor}.");
            let explicit = format!("Find the derivative of 4 * {factor}.");
            assert_eq!(
                compare_statements(&held, &explicit).as_deref(),
                Some("heldout_exact_match")
            );
        }
        assert_eq!(
            compare_statements(
                "Find the derivative of 4 * (sin(x) + 1)^3.",
                "Find the derivative of 4 * [sin(x) + 1]^3."
            )
            .as_deref(),
            Some("heldout_notation_unverified")
        );
        assert_eq!(
            compare_statements("Find f(4) [1].", "Find f(4) * [1]."),
            None
        );
        assert_eq!(
            compare_statements(
                "Find the derivative of 4[1].",
                "Find the derivative of 4 * [1]."
            ),
            None
        );
    }

    #[test]
    fn equal_decimal_values_match_but_distinct_values_do_not() {
        let prompt = "Use the derivative definition for x^2 and explain the steps used to evaluate the derivative at x = -1.";
        for spelling in ["-1.0", "-1.000"] {
            assert_eq!(
                compare_statements(prompt, &prompt.replace("-1", spelling)).as_deref(),
                Some("heldout_exact_match")
            );
        }
        assert_eq!(
            compare_statements(prompt, &prompt.replace("-1", "-.1")),
            None
        );
        let fractional = prompt.replace("-1", "-0.25");
        assert_eq!(
            compare_statements(&fractional, &fractional.replace("0.25", ".2500")).as_deref(),
            Some("heldout_exact_match")
        );
    }

    #[test]
    fn standalone_precision_instruction_does_not_change_the_problem() {
        let statement = "Differentiate the polynomial f(x) = x^3 at x = 1. Explain which rule applies and describe how the exponent changes. Show each step of the calculation in order, write the simplified expression, and check the result by explaining how the requested evaluation point enters the calculation.";
        let edited = format!("{statement} Use 0.01 precision.");
        assert_eq!(
            compare_statements(statement, &edited).as_deref(),
            Some("heldout_near_match")
        );
        assert_eq!(
            compare_statements(statement, &edited.replace("x = 1", "x = .1")),
            None
        );
    }

    #[test]
    fn delimiter_only_function_edits_require_review() {
        for (held, candidate) in [("sin(x)", "sin[x]"), ("f(sin(x))", "f((sin(x)))")] {
            let prompt = format!("Find the derivative of {held}.");
            let edited = format!("Find the derivative of {candidate}.");
            assert_eq!(
                compare_statements(&prompt, &edited).as_deref(),
                Some("heldout_notation_unverified")
            );
            let different = edited.replace("sin", "cos");
            assert_eq!(compare_statements(&prompt, &different), None);
        }
    }

    #[test]
    fn a_single_grouped_variable_product_is_held_for_review() {
        let plain = "Find the derivative of 4*x.";
        for grouped in [
            "Find the derivative of 4*(x).",
            "Find the derivative of 4(x).",
        ] {
            assert_eq!(
                compare_statements(plain, grouped).as_deref(),
                Some("heldout_notation_unverified"),
                "{grouped}"
            );
        }
    }

    #[test]
    fn nested_calls_with_a_small_prose_edit_are_held_for_review() {
        let held = "Differentiate f(sin(x)) and explain where the chain rule applies. Show every intermediate step in order, simplify the derivative, and review the final result carefully. Identify the inner and outer functions, then describe how their individual derivatives contribute to the final calculation before writing your explanation.";
        let edited = held
            .replace("f(sin(x))", "f((sin(x)))")
            .replace("final result", "final answer");
        assert_eq!(
            compare_statements(held, &edited).as_deref(),
            Some("heldout_notation_unverified")
        );
        assert_eq!(
            compare_statements(held, &edited.replace("f((", "g((")),
            None
        );
    }

    #[test]
    fn evaluation_at_the_point_retains_the_value() {
        let held = "Differentiate f(x) = x^3 at the point 0.1 and explain where the power rule applies. Show every intermediate step in order, simplify the derivative, and review the final result carefully. Describe the role of the exponent and the coefficient in each line, then explain how to use the same reasoning at a new evaluation point.";
        for changed in ["0.2", "-0.1"] {
            assert_eq!(
                compare_statements(held, &held.replace("0.1", changed)),
                None
            );
        }
        assert_eq!(
            compare_statements(held, &held.replace("0.1", ".10")).as_deref(),
            Some("heldout_exact_match")
        );
        let negative = held.replace("0.1", "-0.1");
        assert_eq!(
            compare_statements(&negative, &negative.replace("-0.1", "-0.2")),
            None
        );
    }

    #[test]
    fn an_explicit_product_with_a_changed_scope_is_distinct() {
        let held = "Differentiate 4*(x+1) and explain which part of the expression is multiplied by the constant coefficient.";
        let different = held.replace("4*(x+1)", "4*x+1");
        assert_eq!(compare_statements(held, &different), None);
    }

    #[test]
    fn whole_document_equality_does_not_override_distinct_decimal_points() {
        let mut checked = candidate().checked;
        checked.problem.as_mut().unwrap().statement = "Evaluate f'(x) at x = .1.".into();
        let row = dedup::fingerprinted(checked);
        let mut heldout =
            heldout_with(serde_json::json!({"statement": "Evaluate f'(x) at x = 1."}));
        let original = dedup::document(&row.checked).replace(".1", "1");
        heldout.items[0].fingerprint = dedup::fingerprint(&original);
        assert_eq!(
            row.fingerprint.document,
            heldout.items[0].fingerprint.document
        );
        assert!(contamination(&row, &heldout).is_none());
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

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
                .map(statement_fingerprint),
        }
    }
}

/// Canonicalize a numeric factor before a group while parentheses are still
/// present. This equates 4(x + 1), 4*(x + 1) and equivalent adjacent
/// factors without changing digit-suffixed identifiers such as f2(x).
fn statement_fingerprint(statement: &str) -> dedup::Fingerprint {
    let statement = strip_inline_math_formatting(statement)
        .replace(r"\,", " ")
        .replace('\u{2062}', "*")
        .replace('\u{ff3b}', "[")
        .replace('\u{ff3d}', "]");
    let without_citation_brackets = separate_inline_citations(&statement);
    let grouped =
        normalize_group_delimiters(&group_numeric_square_roots(&without_citation_brackets));
    let mut canonical = String::with_capacity(grouped.len());
    let mut start = 0;
    for (offset, _) in grouped.match_indices('(') {
        let segment = &grouped[start..offset];
        let left = segment.trim_end();
        let before_star = left.strip_suffix('*').unwrap_or(left).trim_end();
        let factor_before = before_star.ends_with(')') || ends_with_numeric_factor(before_star);
        if factor_before && starts_math_group(&grouped[offset + 1..]) {
            canonical.push_str(without_zero_fraction(before_star));
            canonical.push('*');
        } else {
            canonical.push_str(segment);
        }
        start = offset;
    }
    canonical.push_str(&grouped[start..]);
    dedup::fingerprint_statement(&canonical)
}

/// Recognize bare square roots only for an unsigned number followed by
/// a delimiter or the end of the statement. Leave compound operands alone.
fn group_numeric_square_roots(text: &str) -> String {
    let mut grouped = String::with_capacity(text.len());
    let mut start = 0;
    for (name, _) in text.match_indices("sqrt") {
        let after_name = name + "sqrt".len();
        if text[..name].ends_with(identifier_character) {
            continue;
        }
        if let Some((integer, end)) = bare_sqrt_argument(&text[after_name..]) {
            grouped.push_str(&text[start..after_name]);
            grouped.push('(');
            grouped.push_str(integer);
            grouped.push(')');
            start = after_name + end;
        }
    }
    grouped.push_str(&text[start..]);
    grouped
}

fn bare_sqrt_argument(after_name: &str) -> Option<(&str, usize)> {
    let remaining = after_name.trim_start();
    if remaining.len() == after_name.len() {
        return None;
    }
    let tail = after_unsigned_number(remaining);
    let number = &remaining[..remaining.len() - tail.len()];
    (!number.is_empty() && ends_bare_sqrt_argument(tail.trim_start()))
        .then_some((number, after_name.len() - tail.len()))
}

fn after_unsigned_number(text: &str) -> &str {
    let after_whole = text.trim_start_matches(|ch: char| ch.is_ascii_digit());
    if after_whole.len() == text.len() {
        return text;
    }
    after_whole
        .strip_prefix('.')
        .filter(|fraction| fraction.starts_with(|ch: char| ch.is_ascii_digit()))
        .map_or(after_whole, |fraction| {
            fraction.trim_start_matches(|ch: char| ch.is_ascii_digit())
        })
}

fn ends_bare_sqrt_argument(tail: &str) -> bool {
    match tail.chars().next() {
        Some('.') => !tail[1..]
            .trim_start()
            .starts_with(|ch: char| ch.is_ascii_digit()),
        Some(',') => !tail[1..].starts_with(|ch: char| ch.is_ascii_digit()),
        Some(ch) => ")]};!?".contains(ch),
        None => true,
    }
}

fn identifier_character(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Unwrap paired inline Markdown spans before checking mathematical adjacency.
/// Unpaired markers and asterisks between operands stay in the input.
fn strip_inline_math_formatting(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    append_inline_math(text, &mut plain, 8);
    plain
}

fn append_inline_math(mut text: &str, plain: &mut String, nesting_left: u8) {
    while let Some(start) = text.find(['*', '_', '\u{60}']) {
        plain.push_str(&text[..start]);
        let marker = text.as_bytes()[start];
        let run = marker_run(&text.as_bytes()[start..], marker);
        let rest = &text[start + run..];
        if let Some(end) = inline_span_end(rest, marker, run, plain) {
            append_inline_span(&rest[..end], plain, marker, nesting_left);
            text = &rest[end + run..];
        } else {
            plain.push_str(&text[start..start + run]);
            text = rest;
        }
    }
    plain.push_str(text);
}

fn append_inline_span(span: &str, plain: &mut String, marker: u8, nesting_left: u8) {
    if marker == b'`' || nesting_left == 0 {
        plain.push_str(span);
    } else {
        append_inline_math(span, plain, nesting_left - 1);
    }
}

fn marker_run(bytes: &[u8], marker: u8) -> usize {
    bytes.iter().take_while(|&&ch| ch == marker).count()
}

fn inline_span_end(rest: &str, marker: u8, run: usize, before: &str) -> Option<usize> {
    // Asterisks open emphasis at a boundary and touch the first character.
    if marker != b'`' && !opens_emphasis(rest, run, before) {
        return None;
    }
    let line = rest.lines().next()?;
    let follows_operand = run == 1 && marker != b'`' && ends_with_math_operand(before);
    closing_marker_offsets(line, marker, run)
        .find(|&index| !follows_operand || is_prose_span(&line[..index], &line[index + run..]))
}

fn closing_marker_offsets(line: &str, marker: u8, run: usize) -> impl Iterator<Item = usize> + '_ {
    line.match_indices(char::from(marker))
        .filter(move |&(index, _)| index > 0 && line.as_bytes()[index - 1] != marker)
        .map(|(index, _)| index)
        .filter(move |&index| {
            marker_run(&line.as_bytes()[index..], marker) == run
                && closes_inline_span(line, index, marker, run)
        })
}

fn opens_emphasis(rest: &str, run: usize, before: &str) -> bool {
    let at_boundary = before
        .chars()
        .next_back()
        .is_none_or(|ch| ch.is_whitespace() || "([{:;,".contains(ch));
    let touches_content = rest.chars().next().is_some_and(|ch| !ch.is_whitespace());
    run <= 2 && at_boundary && touches_content
}

fn is_prose_span(span: &str, after_span: &str) -> bool {
    if matches!(span, "is" | "are" | "was" | "were") {
        let word = after_span.trim_start_matches(char::is_whitespace);
        return word.len() < after_span.len() && starts_prose_word(word);
    }
    span.split_ascii_whitespace()
        .filter(|word| word.len() > 1 && word.bytes().all(|ch| ch.is_ascii_alphabetic()))
        .filter(|word| !dedup::is_standard_function(word))
        .nth(1)
        .is_some()
}

fn starts_prose_word(text: &str) -> bool {
    let word = text.split_ascii_whitespace().next().unwrap_or("");
    let word = word.trim_end_matches(|ch| ".,;:!?)".contains(ch));
    word.len() > 1
        && word.bytes().all(|ch| ch.is_ascii_alphabetic())
        && !dedup::is_standard_function(word)
}

fn ends_with_math_operand(before: &str) -> bool {
    let before = before.trim_end();
    let last_word = before.rsplit(|ch: char| !ch.is_ascii_alphanumeric()).next();
    before.ends_with([')', ']', '}'])
        || last_word.is_some_and(dedup::is_scalar_atom)
        || ends_with_numeric_factor(before)
}

fn closes_inline_span(line: &str, index: usize, marker: u8, run: usize) -> bool {
    if marker == b'`' {
        return true;
    }
    !line[..index].ends_with(char::is_whitespace)
        && line[index + run..]
            .chars()
            .next()
            .is_none_or(|ch| ch.is_whitespace() || "()[]{}.,;:!?^*/+-".contains(ch))
}

/// Recognize a separated numeric citation at the transition back to prose.
/// Keep the citation digits for similarity scoring. Attached brackets and
/// brackets adjacent to arithmetic retain their grouping semantics.
fn separate_inline_citations(statement: &str) -> String {
    let mut result = String::with_capacity(statement.len());
    let mut start = 0;
    for (open, _) in statement.match_indices('[') {
        if let Some(end) = inline_citation_end(statement, open) {
            result.push_str(&statement[start..open]);
            result.push_str(&statement[open + 1..end - 1]);
            start = end;
        }
    }
    result.push_str(&statement[start..]);
    result
}

fn inline_citation_end(statement: &str, open: usize) -> Option<usize> {
    if !statement[..open].ends_with(char::is_whitespace) {
        return None;
    }
    let (label, prose) = statement[open + 1..].split_once(']')?;
    let numeric_label = !label.is_empty() && label.bytes().all(|ch| ch.is_ascii_digit());
    if !numeric_label || !prose.starts_with(char::is_whitespace) {
        return None;
    }
    // A single letter could be an implicitly multiplied variable.
    let mut words = prose.split_whitespace();
    let prose_word = |word: &str| word.len() > 1 && word.bytes().all(|ch| ch.is_ascii_alphabetic());
    (words.next().is_some_and(prose_word) && words.next().is_some_and(prose_word))
        .then_some(open + label.len() + 2)
}

fn normalize_group_delimiters(statement: &str) -> String {
    statement
        .chars()
        .map(|ch| match ch {
            '[' | '{' | '\u{ff08}' | '\u{ff5b}' => '(',
            ']' | '}' | '\u{ff09}' | '\u{ff5d}' => ')',
            _ => ch,
        })
        .collect()
}

fn starts_math_group(after_open: &str) -> bool {
    matching_group_end(after_open).is_some_and(|end| is_math_group(after_open[..end].trim()))
}

fn is_math_group(group: &str) -> bool {
    let folded: String = group.chars().map(dedup::fold_glyph).collect();
    let atom = folded.trim_matches(|ch: char| ch == '(' || ch == ')' || ch.is_whitespace());
    if dedup::is_scalar_atom(atom) {
        return true;
    }
    let separator = |ch: char| ch.is_whitespace() || "()+-*/^=.".contains(ch);
    let mut words = folded.split(separator).filter(|word| !word.is_empty());
    folded.contains(['+', '-', '*', '/', '^', '=', '('])
        && words.next().is_some_and(dedup::is_math_word)
        && words.all(dedup::is_math_word)
}

fn matching_group_end(after_open: &str) -> Option<usize> {
    let mut depth = 0;
    after_open.char_indices().find_map(|(offset, ch)| match ch {
        '(' => {
            depth += 1;
            None
        }
        ')' if depth == 0 => Some(offset),
        ')' => {
            depth -= 1;
            None
        }
        _ => None,
    })
}

fn ends_with_numeric_factor(before_group: &str) -> bool {
    numeric_factor(before_group.trim_end()).is_some()
}

fn numeric_factor(text: &str) -> Option<&str> {
    let prefix = text.trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '.');
    let number = &text[prefix.len()..];
    if prefix.ends_with(identifier_character) || number.is_empty() {
        return None;
    }
    (number.bytes().all(|ch| ch.is_ascii_digit()) || dedup::decimal_parts(number).is_some())
        .then_some(number)
}

fn without_zero_fraction(text: &str) -> &str {
    let Some((_, fraction)) = numeric_factor(text).and_then(dedup::decimal_parts) else {
        return text;
    };
    if fraction.bytes().all(|ch| ch == b'0') {
        &text[..text.len() - fraction.len() - 1]
    } else {
        text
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
        .map(|problem| statement_fingerprint(&problem.statement));
    if let Some(item) = heldout.items.iter().find(|item| {
        item.fingerprint.document == row.fingerprint.document
            && !poses_different_math(item, statement.as_ref())
    }) {
        return Some((
            "heldout_exact_match",
            format!("normalized text matches {}", item.origin),
        ));
    }
    // An identical problem statement under a different `problem_id` still
    // contaminates; compare statements directly when both records have one.
    if let Some(fingerprint) = &statement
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
    heldout
        .items
        .iter()
        .filter(|item| !poses_different_math(item, statement.as_ref()))
        .map(|item| {
            let mut similarity =
                dedup::jaccard(&item.fingerprint.shingles, &row.fingerprint.shingles);
            if let (Some(held), Some(candidate)) = (&item.statement, &statement) {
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
            &["4.0(4 - 3t)^3", "4.000*(4 - 3t)^3"],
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
    fn nested_emphasis_matches_but_code_span_contents_stay_literal() {
        check_frozen_variants(
            "chain",
            "using only 4(4 - 3t)^3.",
            &["using __only *4(4 - 3t)^3*.__"],
            true,
        );
        assert_eq!(
            strip_inline_math_formatting("__Use \u{60}*x*\u{60}.__"),
            "Use *x*."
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
        assert_eq!(
            group_numeric_square_roots("Use sqrt 2.25."),
            "Use sqrt(2.25)."
        );
        assert_eq!(
            group_numeric_square_roots("Use varsqrt 5,4."),
            "Use varsqrt 5,4."
        );
        assert_eq!(
            group_numeric_square_roots("Use sqrt 5 . 6."),
            "Use sqrt 5 . 6."
        );
    }

    #[test]
    fn single_prose_word_emphasis_after_a_number_matches() {
        check_frozen_variants(
            "definition-limit",
            "h = 0 is excluded",
            &["h = 0 *is* excluded"],
            true,
        );
        assert_eq!(strip_inline_math_formatting("2 *x* 4"), "2 *x* 4");
        assert_eq!(strip_inline_math_formatting("2 *is* 4"), "2 *is* 4");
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

//! Stage 3 — deterministic exact and near-duplicate detection over the
//! problem text and the dialogue text together. It runs after
//! decontamination so a contaminated row can never suppress a clean
//! near-duplicate of it.
//!
//! Each row's *document* is its problem text (the verified problem's
//! `statement` when `--problems` matched, else the `problem_id`) followed by
//! every non-system turn's content. Documents are [`normalize`]d, then:
//!
//! - **exact duplicate** — normalized documents match byte-for-byte;
//! - **near duplicate** — the [Jaccard similarity](https://en.wikipedia.org/wiki/Jaccard_index)
//!   of the two documents' word [`SHINGLE_WORDS`]-shingle sets reaches
//!   [`NEAR_DUPLICATE_THRESHOLD`].
//!
//! Rows are compared in input order against the rows already kept: the first
//! occurrence wins and later duplicates are rejected, which makes the result
//! deterministic for a fixed input set. The comparison is O(n²) over kept
//! rows; candidate batches this crate sees are small enough that the
//! quadratic scan is not a bottleneck.

use std::collections::BTreeSet;

use crate::{RejectedRow, Stage, checks::CheckedRow};

/// Jaccard similarity at or above which two rows count as near duplicates.
pub const NEAR_DUPLICATE_THRESHOLD: f64 = 0.85;

/// Words per shingle in the near-duplicate comparison.
pub const SHINGLE_WORDS: usize = 3;

/// A row's normalized text plus the shingle set derived from it.
#[derive(Debug, Clone)]
pub struct Fingerprint {
    /// The normalized document text.
    pub document: String,
    /// Word [`SHINGLE_WORDS`]-shingle set of `document`.
    pub shingles: BTreeSet<String>,
}

/// A checked row plus its dedup/decontamination fingerprint.
#[derive(Debug)]
pub struct Fingerprinted {
    /// The row that passed stage 1.
    pub checked: CheckedRow,
    /// Normalized-text fingerprint of the row's problem + dialogue text.
    pub fingerprint: Fingerprint,
}

/// Fingerprint a checked row for the decontamination and dedup stages.
pub fn fingerprinted(row: CheckedRow) -> Fingerprinted {
    let fingerprint = fingerprint(&document(&row));
    Fingerprinted {
        checked: row,
        fingerprint,
    }
}

/// Keep rows whose document is neither an exact nor a near duplicate of a
/// kept row; reject the rest with `exact_duplicate` / `near_duplicate`.
pub fn run(candidates: Vec<Fingerprinted>, rejected: &mut Vec<RejectedRow>) -> Vec<Fingerprinted> {
    let mut kept: Vec<Fingerprinted> = Vec::new();
    for row in candidates {
        if let Some(other) = kept
            .iter()
            .find(|k| k.fingerprint.document == row.fingerprint.document)
        {
            rejected.push(row.checked.rejected(
                Stage::Dedup,
                "exact_duplicate",
                format!("same normalized text as row {:?}", other.checked.row.row_id),
            ));
            continue;
        }
        if let Some((other, similarity)) = kept
            .iter()
            .map(|k| {
                (
                    k,
                    jaccard(&k.fingerprint.shingles, &row.fingerprint.shingles),
                )
            })
            .filter(|(_, similarity)| *similarity >= NEAR_DUPLICATE_THRESHOLD)
            .max_by(|a, b| a.1.total_cmp(&b.1))
        {
            rejected.push(row.checked.rejected(
                Stage::Dedup,
                "near_duplicate",
                format!(
                    "{similarity:.3} similar to row {:?} (threshold {NEAR_DUPLICATE_THRESHOLD})",
                    other.checked.row.row_id
                ),
            ));
            continue;
        }
        kept.push(row);
    }
    kept
}

/// The text a row is compared on: problem text plus every non-system turn.
/// The problem statement usually also appears inside the first student
/// turn; stating it explicitly keeps the comparison honest when the row
/// embeds it differently.
pub fn document(row: &CheckedRow) -> String {
    let mut text = match &row.problem {
        Some(problem) => problem.statement.clone(),
        None => row.row.problem_id.clone(),
    };
    for turn in &row.row.turns {
        if turn.role == tutor_schema::Role::System {
            continue;
        }
        text.push('\n');
        text.push_str(&turn.content);
    }
    text
}

/// Math operators kept as their own tokens by [`normalize`]: dropping them
/// would make `x^4 - 3x^2` and `x^4 + 3x^2` (different problems with
/// different answers) the same text.
const MATH_OPERATORS: &[char] = &['+', '-', '*', '/', '^', '=', '<', '>', '\''];

/// Normalize `text` for comparison: lowercase ASCII, fold equivalent
/// Unicode operator glyphs to ASCII (`−` → `-`, `′` → `'`, `×` → `*`, …),
/// keep every math operator (`+ - * / ^ = < >` and `'`) as its own token,
/// and collapse every other run of non-ASCII-alphanumeric characters into
/// one ASCII space (`f′(x) = x^4 − 3x^2.` → `f ' x = x ^ 4 - 3x ^ 2`).
/// Brackets, spacing and prose punctuation are rendering; operators and
/// signs change the math.
pub fn normalize(text: &str) -> String {
    normalize_text(text, false)
}

fn normalize_text(text: &str, statement: bool) -> String {
    let text = strip_emphasis(text);
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for (offset, raw) in text.char_indices() {
        let ch = fold_glyph(raw);
        if statement && write_decimal_point(&mut out, &text, offset, pending_space) {
            pending_space = false;
            continue;
        }
        let Some(operator) = notation_token(ch, statement) else {
            pending_space = true;
            continue;
        };
        if pending_space || operator {
            push_separator(&mut out);
        }
        out.push(ch.to_ascii_lowercase());
        pending_space = operator;
    }
    out
}

fn notation_token(ch: char, statement: bool) -> Option<bool> {
    if statement && matches!(ch, '(' | ')' | '[' | ']') {
        Some(true)
    } else {
        token_kind(ch)
    }
}

fn write_decimal_point(out: &mut String, text: &str, offset: usize, separated: bool) -> bool {
    if text.as_bytes()[offset] != b'.' || !retain_decimal_point(text, offset) {
        return false;
    }
    if separated {
        push_separator(out);
    }
    if !out.ends_with(|ch: char| ch.is_ascii_digit()) {
        out.push('0');
    }
    out.push('.');
    true
}

fn retain_decimal_point(text: &str, offset: usize) -> bool {
    let next_is_digit = text
        .as_bytes()
        .get(offset + 1)
        .is_some_and(u8::is_ascii_digit);
    let follows_word = text[..offset].ends_with(|ch: char| {
        ch == '_' || ch == '.' || (ch.is_alphanumeric() && !ch.is_ascii_digit())
    });
    next_is_digit && !follows_word
}

/// `text` with Markdown emphasis markers (`*`/`**` runs that open or close
/// a span — touching text on one side only, with whitespace or prose
/// punctuation on the other) replaced by spaces, so bolding
/// an equation does not add multiplication tokens. A `*` with text on both
/// sides (`3*x`) or spaces on both sides (`3 * x`) is multiplication and is
/// kept.
fn strip_emphasis(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let marker_runs = chars
        .iter()
        .enumerate()
        .filter(|(index, ch)| **ch == '*' && chars.get(index.wrapping_sub(1)) != Some(ch))
        .count();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '*' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        let end = chars[index..]
            .iter()
            .position(|&ch| ch != '*')
            .map_or(chars.len(), |offset| index + offset);
        let spaced =
            |ch: Option<&char>| ch.is_none_or(|ch| ch.is_whitespace() || ".,;:!?".contains(*ch));
        let before_spaced = spaced(index.checked_sub(1).and_then(|i| chars.get(i)));
        // Emphasis markers come in pairs. A lone one-sided `*` is math
        // (`x* -3`), not markup, and must survive normalization.
        if before_spaced == spaced(chars.get(end)) || marker_runs < 2 {
            out.extend(&chars[index..end]);
        } else {
            out.push(' ');
        }
        index = end;
    }
    out
}

/// `Some(is_operator)` for a character [`normalize`] keeps, `None` for a
/// separator.
fn token_kind(ch: char) -> Option<bool> {
    if MATH_OPERATORS.contains(&ch) {
        Some(true)
    } else {
        ch.is_ascii_alphanumeric().then_some(false)
    }
}

/// One space between tokens, never a leading one.
fn push_separator(out: &mut String) {
    if !out.is_empty() {
        out.push(' ');
    }
}

/// The ASCII operator a Unicode math glyph means, else `ch` unchanged.
fn fold_glyph(ch: char) -> char {
    match ch {
        '\u{2212}' | '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}'
        | '\u{FE63}' | '\u{FF0D}' => '-',
        '\u{FF0B}' => '+',
        '\u{00D7}' | '\u{22C5}' | '\u{00B7}' | '\u{2219}' | '\u{2217}' => '*',
        '\u{00F7}' | '\u{2215}' | '\u{2044}' => '/',
        '\u{2032}' | '\u{2019}' | '\u{02B9}' => '\'',
        '\u{FF1D}' => '=',
        _ => ch,
    }
}

/// The math content of a normalized document: its operator tokens and the
/// digit-bearing tokens next to an operator, in order. Two statements whose
/// signatures differ pose different problems however similar their prose
/// is. A number in prose (`in 2 sentences`) has no operator neighbour and
/// does not count, so instructions cannot make equal math look different.
pub fn math_signature(document: &str) -> Vec<&str> {
    let tokens = MathTokens::new(document);
    (0..tokens.len())
        .filter(|&index| tokens.significant(index))
        .map(|index| tokens.token(index))
        .collect()
}

struct MathTokens<'a> {
    tokens: Vec<&'a str>,
}

impl<'a> MathTokens<'a> {
    fn new(document: &'a str) -> Self {
        Self {
            tokens: document.split(' ').filter(|t| !t.is_empty()).collect(),
        }
    }

    fn token(&self, index: usize) -> &'a str {
        self.tokens[index]
    }

    fn len(&self) -> usize {
        self.tokens.len()
    }

    fn significant(&self, index: usize) -> bool {
        let token = self.token(index);
        Self::operator(token)
            || self.function_context(index)
            || call_label(&self.tokens, index)
            || (token.chars().any(|ch| ch.is_ascii_digit()) && self.digit_context(index))
    }

    fn digit_context(&self, index: usize) -> bool {
        self.near_operator(index) || self.near_function(index) || self.evaluation_target(index)
    }

    fn function_context(&self, index: usize) -> bool {
        function_name(self.token(index))
            && (self.near_function_digit(index) || self.before_at_digit(index))
    }

    fn near_function_digit(&self, index: usize) -> bool {
        self.tokens
            .get(index + 1)
            .is_some_and(|next| next.chars().any(|ch| ch.is_ascii_digit()))
    }

    fn before_at_digit(&self, index: usize) -> bool {
        self.tokens.get(index + 1) == Some(&"at")
            && self
                .tokens
                .get(index + 2)
                .is_some_and(|value| value.chars().any(|ch| ch.is_ascii_digit()))
    }

    fn near_operator(&self, index: usize) -> bool {
        [index.wrapping_sub(1), index + 1]
            .iter()
            .any(|&n| self.tokens.get(n).is_some_and(|t| Self::operator(t)))
    }

    fn near_function(&self, index: usize) -> bool {
        index
            .checked_sub(1)
            .and_then(|n| self.tokens.get(n))
            .is_some_and(|t| function_name(t))
    }

    fn evaluation_target(&self, index: usize) -> bool {
        let context = match &self.tokens[..index] {
            [context @ .., "+" | "-"] => context,
            context => context,
        };
        matches!(context, [.., "at"] | [.., "at", "the", "point"])
    }

    fn operator(token: &str) -> bool {
        token
            .chars()
            .all(|ch| MATH_OPERATORS.contains(&ch) || matches!(ch, '(' | ')' | '[' | ']'))
    }
}

fn call_label(tokens: &[&str], index: usize) -> bool {
    let label = tokens[index];
    let is_function = function_name(label) || standard_function(label);
    if !is_function || tokens.get(index + 1) != Some(&"(") {
        return false;
    }
    match tokens.get(index + 2..) {
        Some([name, "(", ..]) if standard_function(name) => true,
        Some([argument, ..]) => starts_scalar_argument(argument),
        _ => false,
    }
}

fn standard_function(token: &str) -> bool {
    matches!(token, "sin" | "cos" | "tan" | "ln" | "log" | "sqrt" | "exp")
}

fn starts_scalar_argument(token: &str) -> bool {
    function_name(token) || unsigned_number(token) || matches!(token, "(" | "+" | "-")
}

pub(crate) fn call_labels(document: &str) -> Vec<&str> {
    let tokens: Vec<_> = document.split_ascii_whitespace().collect();
    tokens
        .iter()
        .enumerate()
        .filter(|&(index, _)| call_label(&tokens, index))
        .map(|(_, &token)| token)
        .collect()
}

fn function_name(token: &str) -> bool {
    token.chars().count() == 1 && token.chars().all(|ch| ch.is_ascii_alphabetic())
}

/// The fingerprint of already-normalized or raw `text`.
pub fn fingerprint(text: &str) -> Fingerprint {
    let document = normalize(text);
    let shingles = shingles(&document);
    Fingerprint { document, shingles }
}

/// Keep numeric literals and mathematical groups for held-out statements only.
pub(crate) fn statement_fingerprint(text: &str) -> Fingerprint {
    let normalized = normalize_text(text, true);
    let tokens: Vec<_> = normalized.split_ascii_whitespace().collect();
    let brackets = arithmetic_brackets(&tokens);
    let document = tokens
        .iter()
        .enumerate()
        .filter(|&(index, token)| {
            *token != "*" || !explicit_numeric_group_factor(&tokens, &brackets, index)
        })
        .map(|(_, token)| canonical_decimal(token))
        .collect::<Vec<_>>()
        .join(" ");
    let shingles = shingles(&grouping_projection(&document));
    Fingerprint { document, shingles }
}

/// Remove group delimiters for similarity checks. Recover the product marker
/// for a numeric coefficient followed by exactly one round-grouped variable.
/// Compound groups can change multiplication scope and keep their distinction.
pub(crate) fn grouping_projection(document: &str) -> String {
    let tokens: Vec<_> = document.split_ascii_whitespace().collect();
    tokens
        .iter()
        .enumerate()
        .filter_map(|(index, &token)| match token {
            "(" if grouped_variable_factor(&tokens, index) => Some("*"),
            "(" | ")" | "[" | "]" => None,
            _ => Some(token),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn grouped_variable_factor(tokens: &[&str], open: usize) -> bool {
    let Some(coefficient) = open.checked_sub(1) else {
        return false;
    };
    matches!(tokens.get(open + 1..), Some([variable, ")", ..]) if function_name(variable))
        && numeric_coefficient(tokens, coefficient)
}

fn canonical_decimal(token: &str) -> &str {
    if token.contains('.') && unsigned_number(token) {
        // Trim the spelling directly to preserve exact values at any precision.
        return token.trim_end_matches('0').trim_end_matches('.');
    }
    token
}

fn unsigned_number(token: &str) -> bool {
    let digits = |value: &str| !value.is_empty() && value.bytes().all(|ch| ch.is_ascii_digit());
    match token.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(token),
    }
}

fn explicit_numeric_group_factor(tokens: &[&str], brackets: &[bool], star: usize) -> bool {
    let Some(number) = star.checked_sub(1) else {
        return false;
    };
    let group = tokens.get(star + 1) == Some(&"(") || brackets.get(star + 1) == Some(&true);
    group && numeric_coefficient(tokens, number)
}

fn numeric_coefficient(tokens: &[&str], index: usize) -> bool {
    // Exclude identifiers and leave power and division contexts unverified.
    let before_number = &tokens[index.saturating_sub(2)..index];
    unsigned_number(tokens[index])
        && !before_number
            .iter()
            .any(|token| matches!(*token, "/" | "^"))
}

/// Locate square groups containing arithmetic in one pass. A lone bracketed
/// number may be a citation, so its delimiter does not qualify as a factor.
fn arithmetic_brackets(tokens: &[&str]) -> Vec<bool> {
    let mut starts = vec![false; tokens.len()];
    let mut groups = Vec::new();
    let mut operators = 0;
    for (index, &token) in tokens.iter().enumerate() {
        match token {
            "[" | "(" => groups.push(OpenGroup {
                token,
                index,
                operators,
            }),
            "]" | ")" => close_group(&mut groups, token, operators, &mut starts),
            "+" | "-" | "*" | "/" | "^" => operators += 1,
            _ => {}
        }
    }
    starts
}

struct OpenGroup<'a> {
    token: &'a str,
    index: usize,
    operators: usize,
}

fn close_group(
    groups: &mut Vec<OpenGroup<'_>>,
    closer: &str,
    operators: usize,
    starts: &mut [bool],
) {
    let Some(group) = groups.pop() else {
        return;
    };
    match (group.token, closer) {
        ("[", "]") => starts[group.index] = operators > group.operators,
        ("(", ")") => {}
        _ => groups.clear(),
    }
}

/// Word [`SHINGLE_WORDS`]-shingle set of a normalized document. Documents
/// shorter than one shingle contribute their whole text as a single
/// shingle, so tiny records still compare.
pub fn shingles(document: &str) -> BTreeSet<String> {
    let words: Vec<&str> = document.split(' ').filter(|w| !w.is_empty()).collect();
    if words.len() <= SHINGLE_WORDS {
        return [document.to_owned()].into_iter().collect();
    }
    words
        .windows(SHINGLE_WORDS)
        .map(|window| window.join(" "))
        .collect()
}

/// Jaccard similarity of two shingle sets. Two empty sets are identical
/// (similarity 1).
pub fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let union = a.union(b).count();
    if union == 0 {
        return 1.0;
    }
    a.intersection(b).count() as f64 / union as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_collapses_punctuation_and_case() {
        assert_eq!(
            normalize("Let f(x) = 3x^2. Compute f'(2)."),
            "let f x = 3x ^ 2 compute f ' 2"
        );
        assert_ne!(
            normalize("x^4 - 3x^2 at 2"),
            normalize("x^4 + 3x^2 at 2"),
            "a sign change is a different problem"
        );
        assert_eq!(normalize("a--b"), "a - - b");
        // Markdown bold is formatting; `*` between operands is multiplication.
        assert_eq!(
            normalize("So **f'(2) = 20**, done."),
            normalize("So f'(2) = 20, done.")
        );
        assert_eq!(normalize("3*x and 3 * x"), "3 * x and 3 * x");
        assert_eq!(normalize("f(x)*2"), "f x * 2");
        assert_eq!(normalize("x* -3"), "x * - 3");
        assert_ne!(
            math_signature(&normalize("Compute f(3).")),
            math_signature(&normalize("Compute f(4).")),
            "the evaluation point is part of the posed math"
        );
        // Prose numbers are not part of the math signature.
        assert_eq!(
            math_signature(&normalize("Compute f'(2) = ? in 2 sentences.")),
            math_signature(&normalize("Compute f'(2) = ?"))
        );
        assert_eq!(
            normalize("Let f(x) = x^4 \u{2212} 3x^2. Compute f\u{2032}(2)."),
            normalize("Let f(x) = x^4 - 3x^2. Compute f'(2).")
        );
        assert_eq!(
            math_signature(&normalize("Let f(x) = 3x^2 - 2x + 5. Compute f'(2).")),
            ["=", "3x", "^", "2", "-", "2x", "+", "5", "'", "2"]
        );
        assert_eq!(normalize("  A\n\nB  "), "a b");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn shingles_of_short_documents() {
        assert_eq!(
            shingles("one two"),
            ["one two".to_owned()].into_iter().collect::<BTreeSet<_>>()
        );
        let set = shingles("a b c d");
        assert!(set.contains("a b c") && set.contains("b c d"));
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn jaccard_scores() {
        let a = shingles("the cat sat on the mat today");
        let b = shingles("the cat sat on the mat today");
        assert_eq!(jaccard(&a, &b), 1.0);
        let c = shingles("completely different words here entirely");
        assert_eq!(jaccard(&a, &c), 0.0);
    }
}

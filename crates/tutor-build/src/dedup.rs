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

use crate::{RejectedRow, Stage, checks::CheckedRow, notation::Statement};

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
    let mut kept: Vec<(Fingerprinted, Option<Fingerprint>)> = Vec::new();
    for row in candidates {
        let statement = posed_question(&row.checked).map(Statement::fingerprint);
        let same_math = |other: &Option<Fingerprint>| match (&statement, other) {
            (Some(left), Some(right)) => {
                math_signature(&left.document) == math_signature(&right.document)
            }
            _ => false,
        };
        if let Some((other, _)) = kept
            .iter()
            .find(|(k, math)| k.fingerprint.document == row.fingerprint.document && same_math(math))
        {
            rejected.push(row.checked.rejected(
                Stage::Dedup,
                "exact_duplicate",
                format!("same normalized text as row {:?}", other.checked.row.row_id),
            ));
            continue;
        }
        if let Some((other, _, similarity)) = kept
            .iter()
            .map(|(k, math)| {
                (
                    k,
                    math,
                    jaccard(&k.fingerprint.shingles, &row.fingerprint.shingles),
                )
            })
            .filter(|(_, math, similarity)| {
                *similarity >= NEAR_DUPLICATE_THRESHOLD && same_math(math)
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))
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
        kept.push((row, statement));
    }
    kept.into_iter().map(|(row, _)| row).collect()
}

/// Handwritten gold can lack verified problem metadata. Only the first
/// student prompt stands in for the statement, never the tutor's prose.
fn posed_question(row: &CheckedRow) -> Option<Statement<'_>> {
    let text = if let Some(problem) = &row.problem {
        &problem.statement
    } else {
        &row.row
            .turns
            .iter()
            .find(|turn| turn.role == tutor_schema::Role::Student)?
            .content
    };
    Statement::checked(text)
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
        text.push_str("\n\n");
        text.push_str(&turn.content);
    }
    text
}

/// Math operators kept as their own tokens by [`normalize`]: dropping them
/// would make `x^4 - 3x^2` and `x^4 + 3x^2` (different problems with
/// different answers) the same text.
const MATH_OPERATORS: &[char] = &['+', '-', '*', '/', '^', '=', '<', '>', '\'', '√'];

/// Normalize `text` for comparison: lowercase ASCII, fold equivalent
/// Unicode operator glyphs to ASCII (`−` → `-`, `′` → `'`, `×` → `*`, …),
/// keep every math operator (`+ - * / ^ = < >` and `'`) as its own token,
/// and collapse every other run of non-ASCII-alphanumeric characters into
/// one ASCII space (`f′(x) = x^4 − 3x^2.` → `f ' x = x ^ 4 - 3x ^ 2`).
/// Brackets, spacing and prose punctuation are rendering; operators and
/// signs change the math.
pub fn normalize(text: &str) -> String {
    normalize_with(
        &strip_emphasis(text).replace('\u{2062}', " "),
        MATH_OPERATORS,
        false,
    )
}

const STATEMENT_OPERATORS: &[char] = &['+', '-', '*', '/', '^', '=', '<', '>', '\'', '√', '(', ')'];

fn normalize_with(text: &str, operators: &[char], keep_decimals: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for (index, raw) in text.char_indices() {
        let ch = fold_glyph(raw);
        let kind = token_kind(ch, operators).or_else(|| {
            (keep_decimals && is_decimal_point(text.as_bytes(), index)).then_some(false)
        });
        let Some(operator) = kind else {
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

fn is_decimal_point(bytes: &[u8], index: usize) -> bool {
    bytes[index] == b'.'
        && bytes
            .get(index.wrapping_sub(1))
            .is_some_and(u8::is_ascii_digit)
        && bytes.get(index + 1).is_some_and(u8::is_ascii_digit)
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
fn token_kind(ch: char, operators: &[char]) -> Option<bool> {
    if operators.contains(&ch) {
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
pub(crate) fn fold_glyph(ch: char) -> char {
    match ch {
        '\u{2212}' | '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}'
        | '\u{FE63}' | '\u{FF0D}' => '-',
        '\u{FF0B}' => '+',
        '\u{00D7}' | '\u{22C5}' | '\u{00B7}' | '\u{2219}' | '\u{2217}' | '\u{2062}' => '*',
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
            tokens: math_tokens(document),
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
            || self.function_call(index)
            || (token.chars().any(|ch| ch.is_ascii_digit()) && self.digit_context(index))
    }

    fn function_call(&self, index: usize) -> bool {
        is_function_label(self.token(index))
            && self.tokens[index + 1..].iter().find(|&&token| token != "'") == Some(&"(")
    }

    fn digit_context(&self, index: usize) -> bool {
        self.near_operator(index) || self.near_function(index) || self.after_function_at(index)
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

    fn after_function_at(&self, index: usize) -> bool {
        index >= 2 && self.tokens[index - 1] == "at" && function_name(self.tokens[index - 2])
    }

    fn operator(token: &str) -> bool {
        token.chars().all(|ch| STATEMENT_OPERATORS.contains(&ch))
    }
}

/// Remove groups whose outer operator binds tightly enough without them.
/// Track only operators at the group's own depth so nested powers and signed
/// literals are classified by their outer operator.
fn math_tokens(document: &str) -> Vec<&str> {
    let tokens: Vec<_> = document.split_ascii_whitespace().collect();
    let mut keep = vec![true; tokens.len()];
    let mut groups = Vec::new();
    for (index, &token) in tokens.iter().enumerate() {
        match token {
            "(" => {
                keep[index] = false;
                groups.push((index, u8::MAX));
            }
            ")" => close_group(&tokens, index, &mut groups, &mut keep),
            _ => record_binding(&tokens, index, groups.last_mut()),
        }
    }
    tokens
        .into_iter()
        .zip(keep)
        .filter_map(|(token, keep)| keep.then_some(token))
        .collect()
}

fn record_binding(tokens: &[&str], index: usize, group: Option<&mut (usize, u8)>) {
    if let (Some(group), Some(binding)) = (group, token_binding(tokens, index)) {
        group.1 = group.1.min(binding);
    }
}

fn token_binding(tokens: &[&str], index: usize) -> Option<u8> {
    if has_implicit_coefficient(tokens[index]) {
        Some(MULTIPLICATIVE)
    } else {
        arithmetic_binding(tokens, index)
    }
}

fn close_group(tokens: &[&str], close: usize, groups: &mut Vec<(usize, u8)>, keep: &mut [bool]) {
    keep[close] = false;
    let Some((open, binding)) = groups.pop() else {
        return;
    };
    let follows_function = has_function_arguments(tokens, open, close);
    let grouped = follows_function || group_changes_binding(tokens, open, close, binding);
    keep[open] = grouped;
    keep[close] = grouped;

    if let Some(parent) = groups
        .last_mut()
        .filter(|parent| inherits_group_binding(tokens, (open, close), grouped, parent.0))
    {
        parent.1 = parent.1.min(binding);
    }
}

fn inherits_group_binding(
    tokens: &[&str],
    (open, close): (usize, usize),
    grouped: bool,
    parent_open: usize,
) -> bool {
    let wrapper = parent_open + 1 == open && tokens.get(close + 1) == Some(&")");
    // Flattening a product after a unary sign exposes its lower precedence.
    // A surrounding power still needs to group the whole signed product.
    let flattened_after_sign = !grouped && arithmetic_binding(tokens, open - 1) == Some(UNARY);
    wrapper || flattened_after_sign
}

const ADDITIVE: u8 = 1;
const MULTIPLICATIVE: u8 = 2;
const UNARY: u8 = 3;
const POWER: u8 = 4;

fn arithmetic_binding(tokens: &[&str], index: usize) -> Option<u8> {
    match tokens.get(index).copied()? {
        "+" | "-" => match index.checked_sub(1).and_then(|i| tokens.get(i)) {
            None | Some(&("(" | "+" | "-" | "*" | "/" | "^" | "=" | "<" | ">")) => Some(UNARY),
            _ => Some(ADDITIVE),
        },
        "*" | "/" => Some(MULTIPLICATIVE),
        "^" => Some(POWER),
        _ => None,
    }
}

pub(crate) fn has_implicit_coefficient(token: &str) -> bool {
    split_coefficient(token).is_some()
}

fn split_coefficient(token: &str) -> Option<(&str, char)> {
    let (end, variable) = token.char_indices().next_back()?;
    let coefficient = &token[..end];
    (variable.is_ascii_alphabetic() && is_unsigned_number(coefficient))
        .then_some((coefficient, variable))
}

fn group_changes_binding(tokens: &[&str], open: usize, close: usize, binding: u8) -> bool {
    let left = open.checked_sub(1);
    let right = arithmetic_binding(tokens, close + 1);
    let left_changes_binding = left
        .and_then(|i| arithmetic_binding(tokens, i).map(|precedence| (tokens[i], precedence)))
        .is_some_and(|(operator, precedence)| binds_before_group(operator, precedence, binding));
    // Power associates to the right, while subtraction and division associate
    // to the left. Addition and multiplication can absorb a right group at
    // their own precedence in these scalar expressions.
    left_changes_binding
        || right.is_some_and(|right| right > binding || (right == binding && right == POWER))
}

fn binds_before_group(operator: &str, precedence: u8, binding: u8) -> bool {
    // A sign on the right of a power belongs to its exponent. A sign on
    // the left still needs grouping to make it part of the base.
    match (operator, precedence, binding) {
        ("^", _, UNARY) | ("+" | "-", UNARY, MULTIPLICATIVE | UNARY) => return false,
        _ => {}
    }
    precedence > binding || (precedence == binding && matches!(operator, "-" | "/"))
}

fn has_function_arguments(tokens: &[&str], open: usize, close: usize) -> bool {
    let name = tokens[..open].iter().rev().find(|&&token| token != "'");
    let arguments = &tokens[open + 1..close];
    name.is_some_and(|name| is_function_label(name))
        && arguments.iter().any(|word| is_scalar_atom(word))
        && arguments
            .iter()
            .all(|word| MathTokens::operator(word) || is_math_word(word))
}

pub(crate) fn is_scalar_atom(word: &str) -> bool {
    is_unsigned_number(word)
        || has_implicit_coefficient(word)
        || matches!(word.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z'])
}

pub(crate) fn is_unsigned_number(word: &str) -> bool {
    (!word.is_empty() && word.bytes().all(|ch| ch.is_ascii_digit()))
        || decimal_parts(word).is_some()
}

pub(crate) fn decimal_parts(word: &str) -> Option<(&str, &str)> {
    let (whole, fraction) = word.split_once('.')?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|ch| ch.is_ascii_digit());
    (digits(whole) && digits(fraction)).then_some((whole, fraction))
}

pub(crate) fn is_math_word(word: &str) -> bool {
    if is_scalar_atom(word) {
        return true;
    }
    match word.as_bytes() {
        [b'a'..=b'z' | b'A'..=b'Z', rest @ ..] if rest.iter().all(u8::is_ascii_digit) => true,
        _ => is_standard_function(word),
    }
}

pub(crate) fn is_standard_function(word: &str) -> bool {
    matches!(word, "sin" | "cos" | "tan" | "ln" | "log" | "sqrt" | "exp")
}

fn is_function_label(word: &str) -> bool {
    is_standard_function(word) || function_name(word)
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

/// Preserve parentheses when comparing problem statements, where grouping
/// can change the posed expression even if every other token is identical.
pub(crate) fn fingerprint_statement(text: &str) -> Fingerprint {
    let words = normalize_with(text, STATEMENT_OPERATORS, true);
    let document = compact_numeric_coefficients(&words);
    let shingles = shingles(&normalize_with(&document, MATH_OPERATORS, true));
    Fingerprint { document, shingles }
}

/// Explicit and juxtaposed numeric coefficients agree in a product.
/// Leave division and exponent operands and possible function calls alone.
fn compact_numeric_coefficients(document: &str) -> String {
    let tokens: Vec<_> = document.split_ascii_whitespace().collect();
    let mut compact = String::with_capacity(document.len());
    let mut cursor = 0;
    while cursor < tokens.len() {
        push_separator(&mut compact);
        push_coefficient_token(&mut compact, tokens[cursor]);
        if has_explicit_numeric_coefficient(&tokens, cursor) {
            compact.push_str(tokens[cursor + 2]);
            cursor += 2;
        }
        cursor += 1;
    }
    compact
}

fn push_coefficient_token(normalized: &mut String, token: &str) {
    if let Some((coefficient, variable)) = split_coefficient(token)
        && let Some((whole, fraction)) = decimal_parts(coefficient)
        && fraction.bytes().all(|digit| digit == b'0')
    {
        normalized.push_str(whole);
        normalized.push(variable);
    } else {
        normalized.push_str(token);
    }
}

fn has_explicit_numeric_coefficient(tokens: &[&str], index: usize) -> bool {
    let Some([number, "*", variable]) = tokens.get(index..index + 3) else {
        return false;
    };
    let right = tokens.get(index + 3);
    is_unsigned_number(number)
        && function_name(variable)
        && !follows_power_or_division(tokens, index)
        && !matches!(right, Some(&("(" | "'")))
}

fn follows_power_or_division(tokens: &[&str], index: usize) -> bool {
    let Some((left, previous)) = index.checked_sub(1).map(|i| (tokens[i], i)) else {
        return false;
    };
    let operator = if arithmetic_binding(tokens, previous) == Some(UNARY) {
        previous.checked_sub(1).map(|i| tokens[i])
    } else {
        Some(left)
    };
    matches!(operator, Some("/" | "^"))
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
    fn math_signatures_preserve_arithmetic_binding() {
        for (grouped, ungrouped) in [
            ("(-29)^2", "-29^2"),
            ("(3x)^2", "3x^2"),
            ("3x^2 - (2x + 5)", "3x^2 - 2x + 5"),
            ("(e^2)^x", "e^2^x"),
            ("-2/(3*y)", "-2/3*y"),
            ("(4 - 3t)^4", "4 - 3t^4"),
        ] {
            let grouped = fingerprint_statement(grouped);
            let ungrouped = fingerprint_statement(ungrouped);
            assert_ne!(
                math_signature(&grouped.document),
                math_signature(&ungrouped.document),
                "{} vs {}",
                grouped.document,
                ungrouped.document
            );
        }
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

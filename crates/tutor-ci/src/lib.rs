//! PR-time data-validation gates.
//!
//! These checks are deliberately small wiring around the canonical schema types
//! and verifier: taxonomy references are compared with `schemas/taxonomy.yaml`,
//! teacher citations are checked fail-closed against `docs/rights.md`, and the
//! verification smoke test invokes `tutor-verify` rather than duplicating its
//! recomputation logic.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tutor_schema::{Answer, GeneratorLanguage, Problem};
use tutor_verify::{ReasonCode, verify};

/// One JSON value read from a committed data file.
#[derive(Debug, Clone)]
pub struct DataRecord {
    /// File the value came from.
    pub path: PathBuf,
    /// One-based line number for JSONL records; `None` for whole-file JSON.
    pub line: Option<usize>,
    /// Raw JSON value. Checks inspect it before typed schema validation so
    /// malformed rows can still produce precise lint diagnostics.
    pub value: Value,
}

impl DataRecord {
    /// Human-readable source location for diagnostics.
    pub fn location(&self) -> String {
        match self.line {
            Some(line) => format!("{}:{line}", self.path.display()),
            None => self.path.display().to_string(),
        }
    }
}

/// Summary of a successful taxonomy lint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaxonomyLintReport {
    /// Number of JSON records inspected.
    pub records: usize,
    /// Number of taxonomy references inspected.
    pub references: usize,
}

/// Summary of a successful rights gate run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RightsGateReport {
    /// Number of JSON records inspected.
    pub records: usize,
    /// Number of teacher citations inspected.
    pub citations: usize,
}

/// Summary of a successful verification smoke test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationSmokeReport {
    /// ID of the known-good problem that passed verification.
    pub problem_id: String,
    /// Reason code the deliberately wrong mutation produced.
    pub rejection_code: String,
}

/// Read `.json` files as one JSON value and `.jsonl` files as one JSON value
/// per non-empty line.
///
/// Parse and IO failures are returned as diagnostics rather than ignored:
/// unparseable committed data must not slip through because a lint could not
/// inspect it.
pub fn read_records(paths: &[PathBuf]) -> Result<Vec<DataRecord>, Vec<String>> {
    let mut records = Vec::new();
    let mut errors = Vec::new();
    for path in paths {
        let (file_records, file_errors) = read_record_file(path);
        records.extend(file_records);
        errors.extend(file_errors);
    }
    if errors.is_empty() {
        Ok(records)
    } else {
        Err(errors)
    }
}

fn read_record_file(path: &Path) -> (Vec<DataRecord>, Vec<String>) {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            return (
                Vec::new(),
                vec![format!(
                    "{}: cannot read data file: {error}",
                    path.display()
                )],
            );
        }
    };
    if is_jsonl(path) {
        read_jsonl_records(path, &text)
    } else {
        read_json_record(path, &text)
    }
}

fn read_jsonl_records(path: &Path, text: &str) -> (Vec<DataRecord>, Vec<String>) {
    let mut records = Vec::new();
    let mut errors = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_record(path, line, Some(index + 1)) {
            Ok(record) => records.push(record),
            Err(error) => errors.push(error),
        }
    }
    (records, errors)
}

fn read_json_record(path: &Path, text: &str) -> (Vec<DataRecord>, Vec<String>) {
    match parse_record(path, text, None) {
        Ok(record) => (vec![record], Vec::new()),
        Err(error) => (Vec::new(), vec![error]),
    }
}

fn parse_record(path: &Path, text: &str, line: Option<usize>) -> Result<DataRecord, String> {
    match serde_json::from_str(text) {
        Ok(value) => Ok(DataRecord {
            path: path.to_owned(),
            line,
            value,
        }),
        Err(error) => {
            let location = match line {
                Some(line) => format!("{}:{line}", path.display()),
                None => path.display().to_string(),
            };
            Err(format!("{location}: not JSON: {error}"))
        }
    }
}

fn is_jsonl(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jsonl"))
}

fn taxonomy_ids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix("- id:"))
        .map(|id| id.trim().to_owned())
        .collect()
}

/// Lint every taxonomy reference in `data_paths` against the entries in
/// `taxonomy_path`. Deprecated ids remain registered ids; absent ids fail.
pub fn lint_taxonomy(
    taxonomy_path: &Path,
    data_paths: &[PathBuf],
) -> Result<TaxonomyLintReport, Vec<String>> {
    let taxonomy_text = fs::read_to_string(taxonomy_path).map_err(|error| {
        vec![format!(
            "{}: cannot read taxonomy: {error}",
            taxonomy_path.display()
        )]
    })?;
    let mut errors = Vec::new();
    let registered = registered_taxonomy_ids(&taxonomy_text, taxonomy_path, &mut errors);
    let records = read_records_allowing_partial(data_paths, &mut errors);
    let references = inspect_taxonomy_references(&records, &registered, taxonomy_path, &mut errors);

    if errors.is_empty() {
        Ok(TaxonomyLintReport {
            records: records.len(),
            references,
        })
    } else {
        Err(errors)
    }
}

fn registered_taxonomy_ids(
    taxonomy_text: &str,
    taxonomy_path: &Path,
    errors: &mut Vec<String>,
) -> BTreeSet<String> {
    let mut registered = BTreeSet::new();
    for id in taxonomy_ids(taxonomy_text) {
        if id.is_empty() {
            errors.push(format!(
                "{}: taxonomy contains an empty misconception id",
                taxonomy_path.display()
            ));
        } else if !registered.insert(id.clone()) {
            errors.push(format!(
                "{}: duplicate taxonomy id {:?}",
                taxonomy_path.display(),
                id
            ));
        }
    }
    if registered.is_empty() {
        errors.push(format!(
            "{}: taxonomy contains no misconception entries",
            taxonomy_path.display()
        ));
    }
    registered
}

fn read_records_allowing_partial(
    data_paths: &[PathBuf],
    errors: &mut Vec<String>,
) -> Vec<DataRecord> {
    match read_records(data_paths) {
        Ok(records) => records,
        Err(read_errors) => {
            errors.extend(read_errors);
            Vec::new()
        }
    }
}

fn inspect_taxonomy_references(
    records: &[DataRecord],
    registered: &BTreeSet<String>,
    taxonomy_path: &Path,
    errors: &mut Vec<String>,
) -> usize {
    let mut references = 0usize;
    for record in records {
        references += inspect_record_taxonomy_references(record, registered, taxonomy_path, errors);
    }
    references
}

fn inspect_record_taxonomy_references(
    record: &DataRecord,
    registered: &BTreeSet<String>,
    taxonomy_path: &Path,
    errors: &mut Vec<String>,
) -> usize {
    let mut references = 0usize;
    for reference in taxonomy_references(record) {
        match reference {
            Ok(reference) => {
                references += 1;
                if !registered.contains(&reference) {
                    errors.push(format!(
                        "{}: orphan misconception id {reference:?} is not registered in {}",
                        record.location(),
                        taxonomy_path.display()
                    ));
                }
            }
            Err(error) => errors.push(format!("{}: {error}", record.location())),
        }
    }
    references
}

fn walk_json_entries(
    value: &Value,
    json_path: &str,
    visit_entry: &mut impl FnMut(&str, &Value, &str, &serde_json::Map<String, Value>),
) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let child_path = format!("{json_path}/{key}");
                visit_entry(key, child, &child_path, map);
                walk_json_entries(child, &child_path, visit_entry);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                walk_json_entries(child, &format!("{json_path}/{index}"), visit_entry);
            }
        }
        _ => {}
    }
}

fn taxonomy_references(record: &DataRecord) -> Vec<Result<String, String>> {
    let mut out = Vec::new();
    walk_json_entries(&record.value, "", &mut |key, child, child_path, _| {
        collect_direct_taxonomy_reference(key, child, child_path, &mut out);
    });
    out
}

fn collect_direct_taxonomy_reference(
    key: &str,
    child: &Value,
    child_path: &str,
    out: &mut Vec<Result<String, String>>,
) {
    match key {
        "misconception" => collect_taxonomy_id(child, child_path, out),
        "misconceptions" | "misconception_ids" => {
            collect_taxonomy_id_list(child, child_path, out);
        }
        _ => {}
    }
}

fn collect_list_items<T>(
    value: &Value,
    json_path: &str,
    out: &mut Vec<Result<T, String>>,
    collect_item: impl Fn(&Value, &str, &mut Vec<Result<T, String>>),
) {
    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                let item_path = format!("{json_path}/{index}");
                if item.is_null() {
                    out.push(Err(format!("{item_path}: list entries must not be null")));
                } else {
                    collect_item(item, &item_path, out);
                }
            }
        }
        Value::Null => {}
        _ => out.push(Err(format!("{json_path}: list must be an array"))),
    }
}

fn collect_taxonomy_id_list(value: &Value, json_path: &str, out: &mut Vec<Result<String, String>>) {
    collect_list_items(value, json_path, out, collect_taxonomy_id);
}

fn collect_taxonomy_id(value: &Value, json_path: &str, out: &mut Vec<Result<String, String>>) {
    match value {
        Value::String(id) => out.push(Ok(id.clone())),
        Value::Null => {}
        _ => out.push(Err(format!(
            "{json_path}: taxonomy reference must be a string id"
        ))),
    }
}

#[derive(Debug)]
struct TeacherCitation {
    json_path: String,
    value: String,
}

/// Check teacher citations in `data_paths` against the rights registry.
///
/// The gate is fail-closed for rows that cite a teacher: if the registry is
/// absent or unreadable, or the citation matches no `allowed` teacher entry
/// with pinned snapshot evidence, those rows fail. A row set with no teacher
/// citations passes without needing the registry, as required for purely
/// procedural rows.
pub fn rights_gate(
    registry_path: &Path,
    data_paths: &[PathBuf],
) -> Result<RightsGateReport, Vec<String>> {
    let records = read_records(data_paths)?;
    let (citations, errors) = collect_record_teacher_citations(&records);
    if !errors.is_empty() {
        return Err(errors);
    }
    if citations.is_empty() {
        return Ok(RightsGateReport {
            records: records.len(),
            citations: 0,
        });
    }

    let allowed = load_allowed_sources(registry_path)?;
    let errors = denied_citation_errors(&citations, &allowed, registry_path);
    if errors.is_empty() {
        Ok(RightsGateReport {
            records: records.len(),
            citations: citations.len(),
        })
    } else {
        Err(errors)
    }
}

fn collect_record_teacher_citations(
    records: &[DataRecord],
) -> (Vec<(String, TeacherCitation)>, Vec<String>) {
    let mut citations = Vec::new();
    let mut errors = Vec::new();
    for record in records {
        for citation in teacher_citations(record) {
            match citation {
                Ok(citation) => citations.push((record.location(), citation)),
                Err(error) => errors.push(format!("{}: {error}", record.location())),
            }
        }
    }
    (citations, errors)
}

fn load_allowed_sources(registry_path: &Path) -> Result<Vec<AllowedSource>, Vec<String>> {
    let registry = fs::read_to_string(registry_path).map_err(|error| {
        vec![format!(
            "{}: cannot read rights registry while rows cite teachers: {error}",
            registry_path.display()
        )]
    })?;
    let allowed = allowed_sources(&registry);
    if allowed.is_empty() {
        Err(vec![format!(
            "{}: no allowed source entries found while rows cite teachers",
            registry_path.display()
        )])
    } else {
        Ok(allowed)
    }
}

fn denied_citation_errors(
    citations: &[(String, TeacherCitation)],
    allowed: &[AllowedSource],
    registry_path: &Path,
) -> Vec<String> {
    citations
        .iter()
        .filter(|(_, citation)| !citation_is_allowed(&citation.value, allowed))
        .map(|(location, citation)| {
            format!(
                "{location}: teacher {:?} at {} has no allowed entry with pinned snapshot evidence in {}",
                citation.value,
                citation.json_path,
                registry_path.display()
            )
        })
        .collect()
}

fn teacher_citations(record: &DataRecord) -> Vec<Result<TeacherCitation, String>> {
    let mut out = Vec::new();
    walk_json_entries(&record.value, "", &mut |key, child, child_path, parent| {
        collect_direct_teacher_citation(key, child, child_path, &mut out);
        if matches!(key, "channel" | "route") && has_teacher_citation(parent) {
            check_teacher_route(child, child_path, &mut out);
        }
    });
    out
}

fn collect_direct_teacher_citation(
    key: &str,
    child: &Value,
    child_path: &str,
    out: &mut Vec<Result<TeacherCitation, String>>,
) {
    match key {
        "teacher" | "teacher_id" => collect_teacher_value(child, child_path, out),
        "teachers" => collect_teacher_list(child, child_path, out),
        "teacher_source" if !child.is_null() => out.push(Err(format!(
            "{child_path}: teacher contribution lacks allowed channel-specific rights"
        ))),
        _ => {}
    }
}

fn has_teacher_citation(map: &serde_json::Map<String, Value>) -> bool {
    let singular = ["teacher", "teacher_id"]
        .iter()
        .any(|key| map.get(*key).is_some_and(|value| !value.is_null()));
    let listed = map.get("teachers").and_then(Value::as_array);
    singular || listed.is_some_and(|items| !items.is_empty())
}

fn check_teacher_route(value: &Value, path: &str, out: &mut Vec<Result<TeacherCitation, String>>) {
    match value.as_str() {
        Some("deepseek_api") => {}
        Some(_) => out.push(Err(format!("{path}: channel has no allowed teacher route"))),
        None => out.push(Err(format!(
            "{path}: teacher channel or route must be a string"
        ))),
    }
}

fn collect_teacher_list(
    value: &Value,
    json_path: &str,
    out: &mut Vec<Result<TeacherCitation, String>>,
) {
    collect_list_items(value, json_path, out, collect_teacher_value);
}

fn collect_teacher_value(
    value: &Value,
    json_path: &str,
    out: &mut Vec<Result<TeacherCitation, String>>,
) {
    match value {
        Value::String(teacher) => out.push(Ok(TeacherCitation {
            json_path: json_path.to_owned(),
            value: teacher.clone(),
        })),
        Value::Null => {}
        Value::Object(map) => collect_teacher_object(map, json_path, out),
        _ => out.push(Err(format!(
            "{json_path}: teacher citation must be a string or object"
        ))),
    }
}

fn collect_teacher_object(
    map: &serde_json::Map<String, Value>,
    json_path: &str,
    out: &mut Vec<Result<TeacherCitation, String>>,
) {
    let routes = ["channel", "route"]
        .into_iter()
        .filter_map(|key| map.get(key).map(|route| (key, route)));
    for (key, route) in routes {
        check_teacher_route(route, &format!("{json_path}/{key}"), out);
    }

    let mut identities = ["id", "name", "model", "checkpoint"]
        .into_iter()
        .filter_map(|key| Some((key, map.get(key)?.as_str()?)))
        .peekable();
    if identities.peek().is_none() {
        out.push(Err(format!(
            "{json_path}: teacher object must name an id, name, model, or checkpoint"
        )));
    }
    for (key, teacher) in identities {
        out.push(Ok(TeacherCitation {
            json_path: format!("{json_path}/{key}"),
            value: teacher.to_owned(),
        }));
    }
}

#[derive(Debug)]
struct AllowedSource {
    aliases: BTreeSet<String>,
    checkpoint_pins: BTreeSet<String>,
    has_snapshot: bool,
}

fn allowed_sources(markdown: &str) -> Vec<AllowedSource> {
    let mut sources = Vec::new();
    for (heading, body) in entry_sections(markdown) {
        if !heading.contains("`allowed`") {
            continue;
        }
        let Some(name) = entry_name(&heading) else {
            continue;
        };
        let mut aliases = BTreeSet::new();
        aliases.insert(normalize(&name));
        let without_parenthetical = strip_parentheticals(&name);
        aliases.insert(normalize(&without_parenthetical));
        aliases.retain(|alias| !alias.is_empty());
        let checkpoint_pins = exact_checkpoint_pins(&body)
            .into_iter()
            .map(|(checkpoint, revision)| normalize(&format!("{checkpoint}{revision}")))
            .collect();
        sources.push(AllowedSource {
            aliases,
            checkpoint_pins,
            has_snapshot: has_terms_evidence(&body),
        });
    }
    sources
}

fn exact_checkpoint_pins(body: &str) -> Vec<(String, String)> {
    body.split("Exact checkpoint:")
        .skip(1)
        .filter_map(|after_label| {
            let after_first_backtick = after_label.split_once('`')?.1;
            let (checkpoint, rest) = after_first_backtick.split_once('`')?;
            let after_revision_backtick = rest.split_once('`')?.1;
            let (revision, _) = after_revision_backtick.split_once('`')?;
            Some((checkpoint.to_owned(), revision.to_owned()))
        })
        .collect()
}

fn has_terms_evidence(body: &str) -> bool {
    let body = body.to_ascii_lowercase();
    body.contains("clause relied on:") && body.contains("snapshot pinned")
}

fn entry_sections(markdown: &str) -> Vec<(String, String)> {
    let mut sections = Vec::new();
    let mut heading: Option<String> = None;
    let mut body = String::new();
    for line in markdown.lines() {
        if line.starts_with("### ") {
            if let Some(previous) = heading.take() {
                sections.push((previous, std::mem::take(&mut body)));
            }
            heading = Some(line.trim_start_matches('#').trim().to_owned());
        } else if heading.is_some() {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(previous) = heading {
        sections.push((previous, body));
    }
    sections
}

fn entry_name(heading: &str) -> Option<String> {
    let (name, _) = heading
        .split_once('—')
        .or_else(|| heading.split_once(" - "))?;
    let mut name = name.trim();
    if let Some((ordinal, rest)) = name.split_once(". ")
        && ordinal.chars().all(|c| c.is_ascii_digit())
    {
        name = rest.trim();
    }
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

fn strip_parentheticals(name: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.trim().to_owned()
}

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn citation_is_allowed(citation: &str, allowed: &[AllowedSource]) -> bool {
    let citation = normalize(citation);
    allowed.iter().any(|source| {
        source.has_snapshot
            && if source.checkpoint_pins.is_empty() {
                source.aliases.contains(&citation)
            } else {
                source.checkpoint_pins.contains(&citation)
            }
    })
}

/// Run the verification smoke test over the committed known-good problem
/// fixture. The good fixture must pass `tutor-verify`; a one-off mutation of
/// its answer must be rejected with `verify_answer_mismatch`.
pub fn verification_smoke(problem_path: &Path) -> Result<VerificationSmokeReport, Vec<String>> {
    let text = fs::read_to_string(problem_path).map_err(|error| {
        vec![format!(
            "{}: cannot read problem fixture: {error}",
            problem_path.display()
        )]
    })?;
    let problem = Problem::from_json(&text).map_err(|error| {
        vec![format!(
            "{}: problem fixture is not schema-valid: {error}",
            problem_path.display()
        )]
    })?;
    if problem.generator.language != GeneratorLanguage::Julia {
        return Err(vec![format!(
            "{}: smoke fixture must be Julia-generated so the in-process Rust verifier is on the opposite side of the boundary",
            problem_path.display()
        )]);
    }

    let verified = verify(&problem).map_err(|rejection| {
        vec![format!(
            "{}: known-good problem was rejected: {rejection}",
            problem_path.display()
        )]
    })?;

    let mut wrong = problem.clone();
    let Answer::Integer { value } = &mut wrong.answer;
    *value = value.checked_add(1).unwrap_or(*value - 1);
    match verify(&wrong) {
        Err(rejection) if rejection.code == ReasonCode::AnswerMismatch => {
            Ok(VerificationSmokeReport {
                problem_id: verified.problem_id,
                rejection_code: rejection.code.as_str().to_owned(),
            })
        }
        Err(rejection) => Err(vec![format!(
            "{}: wrong-answer mutation was rejected with {} instead of verify_answer_mismatch",
            problem_path.display(),
            rejection.code.as_str()
        )]),
        Ok(_) => Err(vec![format!(
            "{}: wrong-answer mutation unexpectedly passed verification",
            problem_path.display()
        )]),
    }
}

//! Decoding of build output into the unified shapes: the model, test
//! results, file diagnostics, and dependency trees, plus the fingerprint of
//! the files a model depends on.
//!
//! Each decode point accepts a public format through the plugin's mapping
//! and a canonical `lithe*` format a plugin's own script can print, so a
//! tool whose output fits no mapping still needs no host code.

use super::decode::{self, join_relative, Format, Workspace};
use super::manifest::{
    BuildSystemDeclaration, DependenciesSource, DependencyDecoder, DependencyRule,
    DiagnosticsDeclaration, DocumentDecoder, LinePattern, ModelDecoder, ModelSource, OutputChannel,
    Severity, TestResultsSource,
};
use super::model::{self, BuildModel, ModelBuilder};
use super::options;
use super::plans::{self, invalid_selection, unavailable};
use super::select::{self, Node};
use lithe_plugin_model::Validation;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub(super) const MAX_TEST_CASES: usize = 10_000;
// Durations cross JSON into JavaScript and must retain exact integer precision.
const MAX_DURATION_MILLIS: u64 = 9_007_199_254_740_991;
const MAX_DIAGNOSTICS: usize = 10_000;
const MAX_DEPENDENCIES: usize = 10_000;
const MAX_DEPENDENCY_DEPTH: usize = 64;
const MAX_MESSAGE: usize = 2_000;
const MAX_SYNC_FILES: usize = 10_000;
/// Version of the canonical `litheTestResults` and `litheDependencies`
/// documents.
const CANONICAL_VERSION: u32 = 0;

impl From<DocumentDecoder> for Format {
    fn from(decoder: DocumentDecoder) -> Self {
        match decoder {
            DocumentDecoder::Toml => Format::Toml,
        }
    }
}

fn model_format(decoder: ModelDecoder) -> Option<Format> {
    match decoder {
        ModelDecoder::JsonStream => Some(Format::JsonStream),
        ModelDecoder::LitheBuildModel => None,
    }
}

fn dependency_format(decoder: DependencyDecoder) -> Option<Format> {
    match decoder {
        DependencyDecoder::JsonStream => Some(Format::JsonStream),
        DependencyDecoder::LitheDependencies => None,
    }
}

fn message_text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.chars().take(MAX_MESSAGE).collect())
}

/// The text a finished command left: its stdout, or the file it wrote.
pub(crate) fn command_output(
    channel: OutputChannel,
    output: Option<&str>,
    output_file: Option<&str>,
) -> Validation<String> {
    match channel {
        OutputChannel::Stdout => output
            .map(|text| decode::bounded_text(text).map(str::to_string))
            .unwrap_or_else(|| Err(plans::invalid_selection("Pass the command's output."))),
        OutputChannel::OutputFile => {
            let path = plans::output_file(output_file, channel)?.unwrap_or_default();
            decode::read_bounded(Path::new(&path))
        }
    }
}

/// A provider's JSON-RPC result, held to the bound of command output.
fn provider_result(result: Option<&Value>) -> Validation<&Value> {
    let result = result.ok_or_else(|| plans::invalid_selection("Pass the provider's result."))?;
    let size = serde_json::to_vec(result).map_or(usize::MAX, |bytes| bytes.len());
    if size > decode::MAX_OUTPUT_BYTES {
        return Err(decode::invalid_output(
            "The provider's result is too large.",
        ));
    }
    Ok(result)
}

// MARK: Model

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecodeModelRequest {
    /// Absolute workspace root.
    pub(crate) workspace_root: String,
    /// Instance root, workspace-relative.
    pub(crate) root: String,
    #[serde(default)]
    pub(crate) output: Option<String>,
    #[serde(default)]
    pub(crate) output_file: Option<String>,
    /// The result of `lithe/build/model`, for a provider model.
    #[serde(default)]
    pub(crate) result: Option<Value>,
    /// Stored option values, for the run entries.
    #[serde(default)]
    pub(crate) options: BTreeMap<String, Value>,
}

/// Reads the model of one instance from wherever the declaration says.
pub(crate) fn read_model(
    build_system: &BuildSystemDeclaration,
    workspace: &Workspace,
    root: &str,
    output: Option<&str>,
    output_file: Option<&str>,
    result: Option<&Value>,
) -> Validation<BuildModel> {
    let mut builder = ModelBuilder::new(build_system, workspace, root);
    match &build_system.model {
        None => return Err(unavailable(build_system, "a model")),
        Some(ModelSource::Static { file, decoder, map }) => {
            let unreadable =
                || decode::invalid_output(format!("The model file {file} cannot be read."));
            let path = workspace
                .read_path(&join_relative(root, file))
                .ok_or_else(unreadable)?;
            let text = decode::read_bounded(&path).map_err(|_| unreadable())?;
            let document = decode::document(&text, (*decoder).into())?;
            model::map_document(&mut builder, map, &document);
        }
        Some(ModelSource::Command {
            output: channel,
            decoder,
            map,
            ..
        }) => {
            let text = command_output(*channel, output, output_file)?;
            match (model_format(*decoder), map) {
                (Some(format), Some(map)) => {
                    model::map_document(&mut builder, map, &decode::document(&text, format)?);
                }
                _ => model::map_canonical(&mut builder, decode::document(&text, Format::Json)?)?,
            }
        }
        Some(ModelSource::Provider) => {
            model::map_canonical(&mut builder, provider_result(result)?.clone())?;
        }
    }
    Ok(builder.finish())
}

/// The first marker present at the instance root, for run entries' source.
pub(crate) fn source_marker(
    build_system: &BuildSystemDeclaration,
    workspace: &Workspace,
    root: &str,
) -> Option<String> {
    build_system
        .detection
        .markers
        .iter()
        .map(|marker| join_relative(root, marker))
        .find(|path| {
            workspace
                .read_path(path)
                .is_some_and(|path| lithe_workspace::fs::is_file(path).unwrap_or(false))
        })
}

/// The model with the run entries derived from it.
pub(crate) fn model_value(
    plugin_id: &str,
    build_system: &BuildSystemDeclaration,
    model: &BuildModel,
    root: &str,
    options: &BTreeMap<String, Value>,
    source: Option<&str>,
) -> Validation<Value> {
    let run = plans::run_entries(plugin_id, build_system, model, root, options, source)?;
    let mut value =
        serde_json::to_value(model).map_err(|error| decode::invalid_output(error.to_string()))?;
    value["run"] = json!(run);
    if !model.option_active_choices.is_empty() {
        let resolved = options::resolve(build_system, options, None);
        let invocation_choices: BTreeMap<_, _> = model
            .option_active_choices
            .keys()
            .filter_map(|id| Some((id, resolved.values.get(id)?.as_array()?)))
            .collect();
        value["optionSelection"] = json!({
            "fingerprint": options::fingerprint(build_system, &resolved),
            "activeChoices": model.option_active_choices,
            "invocationChoices": invocation_choices,
        });
    }
    Ok(value)
}

/// `build.decodeModel`.
pub(crate) fn decode_model(
    plugin_id: &str,
    build_system: &BuildSystemDeclaration,
    request: &DecodeModelRequest,
) -> Validation<Value> {
    let workspace = Workspace::new(&request.workspace_root)?;
    let root = decode::request_path(&request.root, "root")?;
    let model = read_model(
        build_system,
        &workspace,
        &root,
        request.output.as_deref(),
        request.output_file.as_deref(),
        request.result.as_ref(),
    )?;
    let source = source_marker(build_system, &workspace, &root);
    model_value(
        plugin_id,
        build_system,
        &model,
        &root,
        &request.options,
        source.as_deref(),
    )
}

// MARK: Test results

/// Outcome of one test, ordered by severity so the worst invocation wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TestStatus {
    Skipped,
    Passed,
    Failed,
    Error,
}

/// One test case in the canonical shape.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestCaseResult {
    /// Provider-reported project identity; repeated class names in distinct projects remain distinct.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) project: Option<String>,
    pub(crate) suite: String,
    pub(crate) case: String,
    pub(crate) status: TestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) duration_millis: Option<u64>,
    /// Workspace-relative source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) line: Option<usize>,
    /// Number of invocations aggregated into this case.
    #[serde(default = "one")]
    pub(crate) invocations: usize,
}

fn one() -> usize {
    1
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalTestResults {
    format: String,
    version: u32,
    #[serde(default)]
    tests: Vec<TestCaseResult>,
    #[serde(default)]
    coverage: Vec<TestCoverage>,
}

/// Provider-owned completed scope; a missing suite covers its project, and a
/// missing case covers its suite. Hosts never infer coverage from selectors.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct TestCoverage {
    project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suite: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    case: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecodeTestResultsRequest {
    pub(crate) workspace_root: String,
    pub(crate) root: String,
    /// Workspace-relative directory of the project that ran; the whole
    /// instance when absent.
    #[serde(default)]
    pub(crate) project: Option<String>,
    /// Workspace-relative project directories from the current model. A run
    /// without `project` covers the root and every one of them, because
    /// report globs are relative to the project that wrote them.
    #[serde(default)]
    pub(crate) projects: Vec<String>,
    /// The run's combined output.
    #[serde(default)]
    pub(crate) output: String,
    /// Canonical result of this provider operation; never a filesystem fallback.
    #[serde(default)]
    pub(crate) result: Option<Value>,
    /// The run's start; earlier report files are ignored.
    #[serde(default)]
    pub(crate) not_before_millis: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestSummary {
    pub(crate) total: usize,
    pub(crate) passed: usize,
    pub(crate) failed: usize,
    pub(crate) errors: usize,
    pub(crate) skipped: usize,
}

/// Merges invocations of the same case, keeping the most severe outcome and
/// its first message.
pub(crate) fn aggregate(cases: Vec<TestCaseResult>) -> Vec<TestCaseResult> {
    let mut merged: BTreeMap<(Option<String>, String, String), TestCaseResult> = BTreeMap::new();
    for case in cases {
        let key = (case.project.clone(), case.suite.clone(), case.case.clone());
        if !merged.contains_key(&key) && merged.len() >= MAX_TEST_CASES {
            continue;
        }
        match merged.get_mut(&key) {
            None => {
                merged.insert(key, case);
            }
            Some(existing) => {
                existing.invocations += case.invocations.max(1);
                existing.duration_millis = existing
                    .duration_millis
                    .zip(case.duration_millis)
                    .and_then(|(left, right)| left.checked_add(right))
                    .filter(|total| *total <= MAX_DURATION_MILLIS);

                if case.status > existing.status {
                    existing.status = case.status;
                    existing.message = case.message.or(existing.message.take());
                } else if case.status == existing.status && existing.message.is_none() {
                    existing.message = case.message;
                }
                existing.path = existing.path.take().or(case.path);
                existing.line = existing.line.or(case.line);
            }
        }
    }
    merged.into_values().collect()
}

fn summary(cases: &[TestCaseResult]) -> TestSummary {
    let mut summary = TestSummary {
        total: cases.len(),
        ..TestSummary::default()
    };
    for case in cases {
        match case.status {
            TestStatus::Passed => summary.passed += 1,
            TestStatus::Failed => summary.failed += 1,
            TestStatus::Error => summary.errors += 1,
            TestStatus::Skipped => summary.skipped += 1,
        }
    }
    summary
}

/// `build.decodeTestResults`.
pub(crate) fn decode_test_results(
    build_system: &BuildSystemDeclaration,
    request: &DecodeTestResultsRequest,
) -> Validation<Value> {
    let source = build_system
        .test
        .as_ref()
        .and_then(|test| test.results.as_ref())
        .ok_or_else(|| unavailable(build_system, "test results"))?;
    let workspace = Workspace::new(&request.workspace_root)?;
    let root = decode::request_path(&request.root, "root")?;
    let directory = match &request.project {
        Some(project) => decode::request_path(project, "project")?,
        None => root.clone(),
    };
    decode::bounded_text(&request.output)?;
    let cases = match source {
        TestResultsSource::Provider => {
            return inline_test_results(
                request.result.as_ref().ok_or_else(|| {
                    decode::invalid_output("The provider returned no test report.")
                })?,
                &root,
            );
        }
        TestResultsSource::JunitXml { reports } => report_cases(
            &workspace,
            &report_directories(&root, &directory, request)?,
            reports,
            request.not_before_millis,
            |text, base| junit_cases(text, &workspace, base),
        ),
        TestResultsSource::LitheTestResults { reports } => report_cases(
            &workspace,
            &report_directories(&root, &directory, request)?,
            reports,
            request.not_before_millis,
            |text, base| canonical_cases(text, &workspace, base),
        ),
    };
    Ok(summarize_results(cases, Vec::new()))
}

/// Decodes the same inline report for a build provider and for a standalone plugin runner.
/// Filenames are workspace-relative. Reading or searching the workspace is unnecessary.
pub(crate) fn inline_test_results(value: &Value, root: &str) -> Validation<Value> {
    let (cases, coverage) = provider_test_cases(value, root)?;
    Ok(summarize_results(cases, coverage))
}

fn summarize_results(cases: Vec<TestCaseResult>, coverage: Vec<TestCoverage>) -> Value {
    let cases = aggregate(cases);
    let summary = summary(&cases);
    let mut result = json!({
        "tests": cases,
        "summary": summary,
        "success": summary.failed == 0 && summary.errors == 0,
    });
    if !coverage.is_empty() {
        result["coverage"] = json!(coverage);
    }
    result
}

/// Validates an inline report without opening report files or inferring tool semantics.
fn provider_test_cases(
    value: &Value,
    root: &str,
) -> Validation<(Vec<TestCaseResult>, Vec<TestCoverage>)> {
    let invalid = || decode::invalid_output("Invalid provider test report.");
    if serde_json::to_vec(value).map_or(usize::MAX, |bytes| bytes.len()) > decode::MAX_OUTPUT_BYTES
    {
        return Err(invalid());
    }
    let mut document: CanonicalTestResults =
        serde_json::from_value(value.clone()).map_err(|_| invalid())?;
    if document.format != "litheTestResults"
        || document.version != CANONICAL_VERSION
        || document.tests.len() > MAX_TEST_CASES
        || document.coverage.len() > MAX_TEST_CASES
    {
        return Err(invalid());
    }
    for case in &document.tests {
        if case.suite.is_empty()
            || case.case.is_empty()
            || case.suite.len() > 4096
            || case.case.len() > 4096
            || case.suite.chars().any(char::is_control)
            || case.case.chars().any(char::is_control)
            || case
                .message
                .as_ref()
                .is_some_and(|value| value.len() > 65536 || value.contains('\0'))
            || case.invocations == 0
            || case.invocations > 1_000_000
            || case
                .duration_millis
                .is_some_and(|value| value > MAX_DURATION_MILLIS)
            || case
                .line
                .is_some_and(|line| line == 0 || line > i32::MAX as usize)
        {
            return Err(invalid());
        }
        for path in [&case.project, &case.path].into_iter().flatten() {
            let normalized =
                decode::request_path(path, "test report path").map_err(|_| invalid())?;
            if normalized != *path || !decode::contains(root, &normalized) {
                return Err(invalid());
            }
        }
    }
    for scope in &document.coverage {
        let normalized =
            decode::request_path(&scope.project, "test coverage project").map_err(|_| invalid())?;
        if normalized != scope.project
            || !decode::contains(root, &normalized)
            || (scope.case.is_some() && scope.suite.is_none())
            || [&scope.suite, &scope.case]
                .into_iter()
                .flatten()
                .any(|value| {
                    value.is_empty() || value.len() > 4096 || value.chars().any(char::is_control)
                })
        {
            return Err(invalid());
        }
    }
    document.coverage.sort();
    document.coverage.dedup();
    Ok((document.tests, document.coverage))
}

/// Directories whose reports belong to the run: the selected project, or the
/// root and every model project inside it, deepest first so a file two globs
/// reach is read relative to its own project.
pub(super) fn report_directories(
    root: &str,
    directory: &str,
    request: &DecodeTestResultsRequest,
) -> Validation<Vec<String>> {
    let mut directories = BTreeSet::from([directory.to_string()]);
    if request.project.is_none() {
        for project in request.projects.iter().take(model::MAX_PROJECTS) {
            let project = decode::request_path(project, "project")?;
            if decode::contains(root, &project) {
                directories.insert(project);
            }
        }
    }
    let mut directories: Vec<String> = directories.into_iter().collect();
    directories.sort_by_key(|directory| std::cmp::Reverse(model::depth(directory)));
    Ok(directories)
}

fn report_cases(
    workspace: &Workspace,
    directories: &[String],
    reports: &[String],
    not_before_millis: Option<u64>,
    parse: impl Fn(&str, &str) -> Option<Vec<TestCaseResult>>,
) -> Vec<TestCaseResult> {
    let mut seen = BTreeSet::new();
    let mut files = Vec::new();
    for directory in directories {
        let Some(base) = workspace.read_path(directory) else {
            continue;
        };
        for pattern in reports {
            for file in decode::glob(&base, pattern, not_before_millis) {
                if seen.insert(file.clone()) {
                    files.push((file, directory.as_str()));
                }
            }
        }
    }
    // Deterministic regardless of which directory found a file first.
    files.sort();
    let mut cases = Vec::new();
    for (file, directory) in files {
        // A report still being written or damaged loses only its own cases.
        let Ok(text) = decode::read_bounded(&file) else {
            continue;
        };
        if let Some(parsed) = parse(&text, directory) {
            cases.extend(parsed);
        }
        if cases.len() >= MAX_TEST_CASES * 4 {
            break;
        }
    }
    cases
}

fn canonical_cases(text: &str, workspace: &Workspace, base: &str) -> Option<Vec<TestCaseResult>> {
    let document: CanonicalTestResults = serde_json::from_str(text).ok()?;
    if document.format != "litheTestResults" || document.version != CANONICAL_VERSION {
        return None;
    }
    Some(
        document
            .tests
            .into_iter()
            .filter(|case| !case.suite.trim().is_empty() || !case.case.trim().is_empty())
            .map(|mut case| {
                case.message = case.message.as_deref().and_then(message_text);
                case.path = case
                    .path
                    .as_deref()
                    .and_then(|path| workspace.relativize_reported(path, base));
                case.project = case
                    .project
                    .as_deref()
                    .and_then(|path| workspace.relativize_reported(path, base));
                case.invocations = case.invocations.max(1);
                case
            })
            .collect(),
    )
}

fn attribute(element: &BytesStart<'_>, name: &str) -> Option<String> {
    element
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == name)
        .and_then(|attribute| attribute.normalized_value(XmlVersion::Implicit1_0).ok())
        .map(|value| value.into_owned())
}

/// Parses one JUnit XML report: `<testsuite>`/`<testcase>` with
/// `<failure>`, `<error>`, and `<skipped>` children: the de facto report
/// format of pytest, Jest, Go test reporters, and most other runners.
fn junit_cases(text: &str, workspace: &Workspace, base: &str) -> Option<Vec<TestCaseResult>> {
    let mut reader = Reader::from_str(text);
    let mut suites: Vec<String> = Vec::new();
    let mut cases = Vec::new();
    let mut current: Option<TestCaseResult> = None;
    let mut depth_in_case = 0usize;
    let mut capture_message = false;
    let mut pending_message = String::new();
    loop {
        let event = reader.read_event().ok()?;
        match event {
            Event::Start(element) => {
                let name = element.local_name();
                if current.is_some() {
                    depth_in_case += 1;
                    if depth_in_case == 1 {
                        pending_message.clear();
                        capture_message = apply_outcome(current.as_mut()?, &element);
                    }
                } else if name.as_ref() == "testsuite" {
                    suites.push(attribute(&element, "name").unwrap_or_default());
                } else if name.as_ref() == "testcase" {
                    current = Some(junit_case(&element, &suites, workspace, base));
                    depth_in_case = 0;
                }
            }
            Event::Empty(element) => {
                let name = element.local_name();
                if let Some(case) = current.as_mut() {
                    if depth_in_case == 0 {
                        apply_outcome(case, &element);
                    }
                } else if name.as_ref() == "testcase" {
                    cases.push(junit_case(&element, &suites, workspace, base));
                }
            }
            Event::Text(text) => {
                if capture_message && current.as_ref().is_some_and(|case| case.message.is_none()) {
                    pending_message.push_str(&text.xml_content(XmlVersion::Implicit1_0));
                }
            }
            Event::GeneralRef(entity) => {
                if capture_message && current.as_ref().is_some_and(|case| case.message.is_none()) {
                    pending_message.push('&');
                    pending_message.push_str(&entity);
                    pending_message.push(';');
                }
            }
            Event::CData(text) => {
                if capture_message {
                    if let Some(case) = current.as_mut().filter(|case| case.message.is_none()) {
                        flush_pending_message(case, &mut pending_message);
                        if case.message.is_none() {
                            case.message = message_text(&text);
                        }
                    }
                }
            }
            Event::End(element) => {
                let name = element.local_name();
                if current.is_some() {
                    if depth_in_case == 0 && name.as_ref() == "testcase" {
                        cases.push(current.take()?);
                    } else {
                        if let Some(case) = current.as_mut() {
                            flush_pending_message(case, &mut pending_message);
                        }
                        depth_in_case = depth_in_case.saturating_sub(1);
                        capture_message = false;
                    }
                } else if name.as_ref() == "testsuite" {
                    suites.pop();
                }
            }
            Event::Eof => break,
            _ => {}
        }
        if cases.len() >= MAX_TEST_CASES {
            break;
        }
    }
    Some(cases)
}

fn flush_pending_message(case: &mut TestCaseResult, pending: &mut String) {
    if pending.is_empty() {
        return;
    }
    if case.message.is_none() {
        case.message = quick_xml::escape::unescape(pending)
            .ok()
            .as_deref()
            .and_then(message_text);
    }
    pending.clear();
}

fn junit_case(
    element: &BytesStart<'_>,
    suites: &[String],
    workspace: &Workspace,
    base: &str,
) -> TestCaseResult {
    let suite = attribute(element, "classname")
        .filter(|name| !name.is_empty())
        .or_else(|| suites.iter().rev().find(|name| !name.is_empty()).cloned())
        .unwrap_or_default();
    let duration_millis = attribute(element, "time")
        .and_then(|time| time.trim().replace(',', "").parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map(|seconds| (seconds * 1000.0).round() as u64);
    TestCaseResult {
        project: None,
        suite,
        case: attribute(element, "name").unwrap_or_default(),
        status: TestStatus::Passed,
        message: None,
        duration_millis,
        path: attribute(element, "file")
            .and_then(|file| workspace.relativize_reported(&file, base)),
        line: attribute(element, "line").and_then(|line| line.parse().ok()),
        invocations: 1,
    }
}

/// Applies a `<failure>`, `<error>`, or `<skipped>` child. Returns whether
/// its text may carry the message.
fn apply_outcome(case: &mut TestCaseResult, element: &BytesStart<'_>) -> bool {
    let status = match element.local_name().as_ref() {
        "failure" => TestStatus::Failed,
        "error" => TestStatus::Error,
        "skipped" => TestStatus::Skipped,
        _ => return false,
    };
    // A skipped marker never hides a failure in the same case.
    if case.status == TestStatus::Passed || status > case.status {
        case.status = status;
        case.message = attribute(element, "message")
            .as_deref()
            .and_then(message_text);
    }
    status != TestStatus::Skipped
}

// MARK: Diagnostics

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecodeDiagnosticsRequest {
    pub(crate) workspace_root: String,
    pub(crate) root: String,
    pub(crate) output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Diagnostic {
    pub(crate) path: String,
    pub(crate) line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) column: Option<usize>,
    pub(crate) severity: &'static str,
    pub(crate) message: String,
}

/// A canonical diagnostic line: `{"lithe":"diagnostic", ...}`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalDiagnostic {
    lithe: String,
    path: String,
    line: usize,
    #[serde(default)]
    column: Option<usize>,
    #[serde(default)]
    severity: Option<Severity>,
    message: String,
}

fn severity_named(name: &str) -> Option<Severity> {
    match name.trim().to_ascii_lowercase().as_str() {
        "error" | "fatal" | "err" | "e" => Some(Severity::Error),
        "warning" | "warn" | "w" => Some(Severity::Warning),
        "information" | "info" | "note" | "i" => Some(Severity::Information),
        "hint" | "help" => Some(Severity::Hint),
        _ => None,
    }
}

fn strip_ansi(line: &str, ansi: &Regex) -> String {
    ansi.replace_all(line, "").into_owned()
}

fn line_diagnostic(
    pattern: &LinePattern,
    regex: &Regex,
    line: &str,
    workspace: &Workspace,
    root: &str,
) -> Option<Diagnostic> {
    let captures = regex.captures(line)?;
    let group = |index: usize| captures.get(index).map(|value| value.as_str());
    let path = workspace.relativize_reported(group(pattern.file)?, root)?;
    let line_number = group(pattern.line)?
        .trim()
        .parse()
        .ok()
        .filter(|line| *line > 0)?;
    let column = pattern
        .column
        .and_then(group)
        .and_then(|column| column.trim().parse().ok())
        .filter(|column| *column > 0);
    let message = message_text(group(pattern.message)?)?;
    let severity = pattern
        .severity
        .and_then(group)
        .and_then(|raw| {
            pattern
                .severities
                .get(raw)
                .copied()
                .or_else(|| severity_named(raw))
        })
        .or(pattern.default_severity)
        .unwrap_or(Severity::Error);
    Some(Diagnostic {
        path,
        line: line_number,
        column,
        severity: severity.as_str(),
        message,
    })
}

/// `build.decodeDiagnostics`: file diagnostics in output order, without
/// duplicates.
pub(crate) fn decode_diagnostics(
    build_system: &BuildSystemDeclaration,
    request: &DecodeDiagnosticsRequest,
) -> Validation<Value> {
    let declaration = build_system
        .diagnostics
        .as_ref()
        .ok_or_else(|| unavailable(build_system, "diagnostics"))?;
    let workspace = Workspace::new(&request.workspace_root)?;
    let root = decode::request_path(&request.root, "root")?;
    let output = decode::bounded_text(&request.output)?;
    let ansi =
        Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").expect("static ANSI escape expression is valid");
    let patterns: Vec<(&LinePattern, Regex)> = match declaration {
        DiagnosticsDeclaration::LineMatcher { patterns } => patterns
            .iter()
            .filter_map(|pattern| Some((pattern, Regex::new(&pattern.regex).ok()?)))
            .collect(),
        DiagnosticsDeclaration::LitheDiagnostics => Vec::new(),
    };
    let canonical = matches!(declaration, DiagnosticsDeclaration::LitheDiagnostics);
    let mut seen = BTreeSet::new();
    let mut diagnostics = Vec::new();
    for raw in output.lines() {
        let line = strip_ansi(raw, &ansi);
        let diagnostic = if canonical {
            canonical_diagnostic(&line, &workspace, &root)
        } else {
            patterns.iter().find_map(|(pattern, regex)| {
                line_diagnostic(pattern, regex, &line, &workspace, &root)
            })
        };
        if let Some(diagnostic) = diagnostic {
            if seen.insert(diagnostic.clone()) {
                diagnostics.push(diagnostic);
            }
            if diagnostics.len() >= MAX_DIAGNOSTICS {
                break;
            }
        }
    }
    Ok(json!(diagnostics))
}

fn canonical_diagnostic(line: &str, workspace: &Workspace, root: &str) -> Option<Diagnostic> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    let diagnostic: CanonicalDiagnostic = serde_json::from_str(line).ok()?;
    if diagnostic.lithe != "diagnostic" || diagnostic.line == 0 {
        return None;
    }
    Some(Diagnostic {
        path: workspace.relativize_reported(&diagnostic.path, root)?,
        line: diagnostic.line,
        column: diagnostic.column.filter(|column| *column > 0),
        severity: diagnostic.severity.unwrap_or(Severity::Error).as_str(),
        message: message_text(&diagnostic.message)?,
    })
}

// MARK: Dependencies

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecodeDependenciesRequest {
    pub(crate) workspace_root: String,
    pub(crate) root: String,
    /// Workspace-relative directory of the project the plan selected.
    #[serde(default)]
    pub(crate) project: Option<String>,
    #[serde(default)]
    pub(crate) output: Option<String>,
    #[serde(default)]
    pub(crate) output_file: Option<String>,
    /// The result of `lithe/build/dependencies`, for provider dependencies.
    #[serde(default)]
    pub(crate) result: Option<Value>,
}

/// One dependency node in the canonical shape.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DependencyNode {
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) properties: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) children: Vec<DependencyNode>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalDependencies {
    format: String,
    version: u32,
    #[serde(default)]
    dependencies: Vec<DependencyNode>,
}

/// Bounds a tree in node count and depth, dropping what lies beyond.
fn bound_tree(nodes: Vec<DependencyNode>, depth: usize, budget: &mut usize) -> Vec<DependencyNode> {
    let mut kept = Vec::new();
    for mut node in nodes {
        if *budget == 0 || node.name.trim().is_empty() {
            continue;
        }
        *budget -= 1;
        node.children = if depth + 1 >= MAX_DEPENDENCY_DEPTH {
            Vec::new()
        } else {
            bound_tree(std::mem::take(&mut node.children), depth + 1, budget)
        };
        kept.push(node);
    }
    kept
}

fn map_dependency(
    rule: &DependencyRule,
    document: &Value,
    node: &Node<'_>,
    budget: &mut usize,
) -> Option<DependencyNode> {
    if *budget == 0 {
        return None;
    }
    let name = rule.name.text(document, node)?;
    *budget -= 1;
    let text =
        |spec: &Option<select::FieldSpec>| spec.as_ref().and_then(|spec| spec.text(document, node));
    let properties = rule
        .properties
        .iter()
        .filter_map(|(key, spec)| Some((key.clone(), spec.text(document, node)?)))
        .collect();
    Some(DependencyNode {
        name,
        group: text(&rule.group),
        version: text(&rule.version),
        scope: text(&rule.scope),
        properties,
        children: Vec::new(),
    })
}

/// The nodes of a `litheDependencies` document, bounded.
fn canonical_dependencies(
    document: Result<CanonicalDependencies, serde_json::Error>,
    budget: &mut usize,
) -> Validation<Vec<DependencyNode>> {
    let document = document.map_err(|error| {
        decode::invalid_output(format!(
            "The output is not a litheDependencies document: {error}"
        ))
    })?;
    if document.format != "litheDependencies" || document.version != CANONICAL_VERSION {
        return Err(decode::invalid_output(format!(
            "Expected litheDependencies version {CANONICAL_VERSION}."
        )));
    }
    Ok(bound_tree(document.dependencies, 0, budget))
}

/// `build.decodeDependencies`.
pub(crate) fn decode_dependencies(
    build_system: &BuildSystemDeclaration,
    request: &DecodeDependenciesRequest,
) -> Validation<Value> {
    let source = build_system
        .dependencies
        .as_ref()
        .ok_or_else(|| unavailable(build_system, "dependencies"))?;
    // Validated for parity with the other decoders; dependency output names
    // coordinates, not workspace files.
    Workspace::new(&request.workspace_root)?;
    let root = decode::request_path(&request.root, "root")?;
    let project = match &request.project {
        Some(project) => decode::request_path(project, "project")?,
        None => root.clone(),
    };
    if !decode::contains(&root, &project) {
        return Err(invalid_selection(
            "The project is outside the build-system root.",
        ));
    }
    let mut budget = MAX_DEPENDENCIES;
    let nodes = match source {
        DependenciesSource::Command {
            output,
            decoder,
            map,
            ..
        } => {
            let text = command_output(
                *output,
                request.output.as_deref(),
                request.output_file.as_deref(),
            )?;
            match (dependency_format(*decoder), map) {
                (Some(format), Some(rule)) => {
                    let document = decode::document(&text, format)?;
                    let root_node = Node::root(&document);
                    select::nodes(&rule.each, &document, &root_node)
                        .iter()
                        .filter(|node| select::all_hold(&rule.filter, &document, node))
                        .filter_map(|node| map_dependency(rule, &document, node, &mut budget))
                        .collect()
                }
                _ => canonical_dependencies(serde_json::from_str(&text), &mut budget)?,
            }
        }
        DependenciesSource::Provider { .. } => canonical_dependencies(
            CanonicalDependencies::deserialize(provider_result(request.result.as_ref())?),
            &mut budget,
        )?,
    };
    Ok(json!({
        "project": project,
        "dependencies": nodes,
        "truncated": budget == 0,
    }))
}

// MARK: Sync fingerprint

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncFingerprintRequest {
    pub(crate) workspace_root: String,
    pub(crate) root: String,
    /// Workspace-relative project directories from the current model.
    #[serde(default)]
    pub(crate) projects: Vec<String>,
    #[serde(default)]
    pub(crate) options: BTreeMap<String, Value>,
}

/// `build.syncFingerprint`: a digest of the markers, the static model file,
/// the declared watch files of the root, and the options. A changed digest
/// means the model is stale. `watch` lists the root's watch files plus the
/// watch files of every reported project, present or not, so the host also
/// notices a file being created or changed in a project directory.
///
/// The digest intentionally excludes project-derived paths: `projects` comes
/// from the model itself, so hashing those paths made a freshly loaded model
/// invalidate its own fingerprint and schedule another sync.
pub(crate) fn sync_fingerprint(
    build_system: &BuildSystemDeclaration,
    request: &SyncFingerprintRequest,
) -> Validation<Value> {
    let workspace = Workspace::new(&request.workspace_root)?;
    let root = decode::request_path(&request.root, "root")?;
    let mut identity_files = BTreeSet::new();
    for marker in &build_system.detection.markers {
        identity_files.insert(join_relative(&root, marker));
    }
    if let Some(ModelSource::Static { file, .. }) = &build_system.model {
        identity_files.insert(join_relative(&root, file));
    }
    let mut files = identity_files.clone();
    if let Some(sync) = &build_system.sync {
        for file in &sync.watch {
            identity_files.insert(join_relative(&root, file));
        }
        let mut directories = BTreeSet::from([root.clone()]);
        for project in request.projects.iter().take(MAX_SYNC_FILES) {
            let project = decode::request_path(project, "project")?;
            if decode::contains(&root, &project) {
                directories.insert(project);
            }
        }
        for directory in &directories {
            for file in &sync.watch {
                files.insert(join_relative(directory, file));
            }
        }
    }
    let watch: Vec<String> = files.into_iter().take(MAX_SYNC_FILES).collect();
    let resolved = options::resolve(build_system, &request.options, None);
    let mut hasher = Sha256::new();
    hasher.update(b"lithe.build.sync/2\0");
    hasher.update(options::fingerprint(build_system, &resolved).as_bytes());
    for file in &identity_files {
        hasher.update([0]);
        hasher.update(file.as_bytes());
        hasher.update([0]);
        match workspace
            .read_path(file)
            .and_then(|path| decode::read_bytes_bounded(&path))
        {
            Some(bytes) => hasher.update(Sha256::digest(&bytes)),
            None => hasher.update(b"absent"),
        }
    }
    Ok(json!({
        "fingerprint": format!("{:x}", hasher.finalize()),
        "watch": watch,
    }))
}

#[cfg(test)]
mod inline_runner_tests {
    use super::*;

    #[test]
    fn standalone_report_requires_an_explicit_tests_array() {
        let mut report = json!({"format": "litheTestResults", "version": 0});
        let rejected = crate::build_decode_inline_test_results_command(report.clone()).unwrap();
        assert_eq!(rejected["error"]["code"], "plugin.build.invalidOutput");

        report["tests"] = json!([]);
        let empty = crate::build_decode_inline_test_results_command(report).unwrap();
        assert_eq!(empty["status"], "ok");
        assert_eq!(empty["results"]["tests"], json!([]));
    }

    #[test]
    fn standalone_report_uses_provider_validation_and_outcomes() {
        let mut report = json!({"format":"litheTestResults","version":0,"tests":[{"suite":"cart","case":"add","status":"failed","path":"tests/cart.txt","line":2},{"suite":"cart","case":"add","status":"passed"}]});
        let results = inline_test_results(&report, ".").unwrap();
        assert_eq!(results["tests"][0]["invocations"], 2);
        assert_eq!(results["summary"]["failed"], 1);
        report["tests"][0]["path"] = json!("../outside");
        assert!(inline_test_results(&report, ".").is_err());
    }
}

#[cfg(test)]
mod junit_tests {
    use super::*;

    #[test]
    fn junit_report_decodes_entities_in_attributes_and_text() {
        let workspace = Workspace::new("/").unwrap();
        let xml = concat!(
            r#"<testsuite name="suite">"#,
            r#"<testcase name="attr"><failure message="A &amp; B"/></testcase>"#,
            r#"<testcase name="text"><failure>less &lt; more &amp; &#33;</failure></testcase>"#,
            r#"</testsuite>"#,
        );
        let cases = junit_cases(xml, &workspace, "/").unwrap();
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].status, TestStatus::Failed);
        assert_eq!(cases[0].message.as_deref(), Some("A & B"));
        assert_eq!(cases[1].status, TestStatus::Failed);
        assert_eq!(cases[1].message.as_deref(), Some("less < more & !"));
    }
}

#[cfg(test)]
mod sync_fingerprint_tests {
    use super::*;

    fn declaration() -> BuildSystemDeclaration {
        let manifest: Value = serde_json::from_str(include_str!(
            "../../../../shared/plugins/contract/v1/fixtures/build-systems/build-static-file.plugin.json"
        ))
        .unwrap();
        serde_json::from_value(manifest["buildSystems"][0].clone()).unwrap()
    }

    fn request(root: &str, projects: Vec<String>) -> SyncFingerprintRequest {
        SyncFingerprintRequest {
            workspace_root: root.to_string(),
            root: ".".into(),
            projects,
            options: BTreeMap::new(),
        }
    }

    #[test]
    fn sync_fingerprint_ignores_model_projects_but_watches_them() {
        let root = std::env::temp_dir().join(format!("lithe-sync-fp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("mod-a")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"app\"\n").unwrap();
        std::fs::write(root.join("Cargo.lock"), "version = 3\n").unwrap();
        std::fs::write(root.join("mod-a/Cargo.toml"), "[package]\nname = \"mod-a\"\n").unwrap();

        let declaration = declaration();
        let root = root.to_string_lossy().into_owned();
        let before = sync_fingerprint(&declaration, &request(&root, vec![])).unwrap();
        let after = sync_fingerprint(
            &declaration,
            &request(&root, vec![".".into(), "mod-a".into()]),
        )
        .unwrap();
        assert_eq!(before["fingerprint"], after["fingerprint"]);
        assert!(after["watch"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == "mod-a/Cargo.toml"));

        std::fs::write(
            std::path::Path::new(&root).join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"2\"\n",
        )
        .unwrap();
        let changed = sync_fingerprint(
            &declaration,
            &request(&root, vec![".".into(), "mod-a".into()]),
        )
        .unwrap();
        assert_ne!(changed["fingerprint"], after["fingerprint"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

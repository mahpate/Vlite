#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, CampaignBinding, S7Counts, S7Evidence,
    },
};

const MAX_JSON: u64 = 1_048_576;
const MAX_LOG: u64 = 67_108_864;
const MAX_SAFE_UINT: u64 = 9_007_199_254_740_991;

pub(in crate::server) struct S7Expectation<'a> {
    pub repository: &'a str,
    pub workflow_path: &'a str,
    pub job_name: &'a str,
    pub required: &'a [(&'a str, &'a str)],
}

fn missing(check: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 D9 v1 verify_s7: {check}"),
    )
}

fn text(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4096 && s.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// G's helpers are private. Keep this restricted profile identical to G's:
// printable ASCII strings, safe unsigned integers, and sorted JSON object keys.
fn canonical<T: Serialize>(record: &T) -> Result<Vec<u8>, ApiError> {
    fn restricted(value: &Value) -> bool {
        match value {
            Value::String(s) => s.len() <= 4096 && s.bytes().all(|b| (0x20..=0x7e).contains(&b)),
            Value::Number(n) => n.as_u64().is_some_and(|n| n <= MAX_SAFE_UINT),
            Value::Array(values) => values.iter().all(restricted),
            Value::Object(values) => values.iter().all(|(k, v)| k.is_ascii() && restricted(v)),
            _ => false,
        }
    }
    let value = serde_json::to_value(record).map_err(|_| missing("record encoding failed"))?;
    if !restricted(&value) {
        return Err(missing(
            "record is outside the restricted canonical profile",
        ));
    }
    serde_json::to_vec(&value).map_err(|_| missing("record encoding failed"))
}

pub(in crate::server) fn required_cases_sha256(cases: &[(&str, &str)]) -> Result<String, ApiError> {
    if cases.is_empty()
        || cases
            .iter()
            .any(|(target, case)| !text(target) || !text(case))
        || !cases.windows(2).all(|pair| pair[0] < pair[1])
    {
        return Err(missing(
            "required cases must be nonempty, printable and strictly sorted",
        ));
    }
    #[derive(Serialize)]
    struct Required<'a> {
        case: &'a str,
        target: &'a str,
    }
    let records: Vec<_> = cases
        .iter()
        .map(|(target, case)| Required { case, target })
        .collect();
    Ok(format!("{:x}", Sha256::digest(canonical(&records)?)))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRecord {
    schema: String,
    repository: String,
    head_sha: String,
    workflow: Workflow,
    run: Run,
    job: Job,
    sources: Sources,
    cases: Vec<Case>,
    counts: S7Counts,
    tested_executables: Vec<Executable>,
    captured_unix_ms: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Workflow {
    path: String,
    commit: String,
    blob_oid: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    id: u64,
    attempt: u64,
    conclusion: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    id: u64,
    name: String,
    conclusion: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sources {
    run: ArtifactRef,
    job: ArtifactRef,
    log: ArtifactRef,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Ok,
    Failed,
    Ignored,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    target: String,
    case: String,
    outcome: Outcome,
}

impl Case {
    fn pair(&self) -> (&str, &str) {
        (&self.target, &self.case)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Executable {
    target: String,
    sha256: String,
}

fn counts<'a>(cases: impl Iterator<Item = &'a Case>) -> S7Counts {
    let mut result = S7Counts {
        expected: 0,
        passed: 0,
        failed: 0,
        ignored: 0,
    };
    for case in cases {
        result.expected += 1;
        match case.outcome {
            Outcome::Ok => result.passed += 1,
            Outcome::Failed => result.failed += 1,
            Outcome::Ignored => result.ignored += 1,
        }
    }
    result
}

fn raw_json(bytes: &[u8]) -> Result<Value, ApiError> {
    if bytes.len() as u64 > MAX_JSON {
        return Err(missing("raw JSON exceeds its bound"));
    }
    serde_json::from_slice(bytes).map_err(|_| missing("raw JSON is malformed"))
}

#[allow(clippy::type_complexity, reason = "P3's fixed evidence-reader API")]
pub(in crate::server) fn verify_s7_result(
    binding: &CampaignBinding,
    s7: &S7Evidence,
    expected: &S7Expectation<'_>,
    read: &dyn Fn(&ArtifactRef, u64) -> Result<Vec<u8>, ApiError>,
) -> Result<(), ApiError> {
    let bytes = read(&s7.retained_result, MAX_JSON)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(missing("W2 exceeds its bound"));
    }
    let result: ResultRecord =
        serde_json::from_slice(&bytes).map_err(|_| missing("W2 is malformed or not closed"))?;
    if canonical(&result)? != bytes {
        return Err(missing("W2 is not canonical"));
    }
    let repository = serde_json::to_value(s7.repository)
        .map_err(|_| missing("S7 repository encoding failed"))?;
    if result.schema != "vlite.s8-s7-result/1"
        || result.repository != expected.repository
        || repository.as_str() != Some(expected.repository)
        || result.head_sha != s7.implementation_commit
        || result.head_sha != binding.candidate_commit
        || !hex(&result.head_sha, 40)
        || result.workflow.path != expected.workflow_path
        || result.workflow.commit != s7.workflow_commit
        || !hex(&result.workflow.commit, 40)
        || !hex(&result.workflow.blob_oid, 40)
        || result.run.id != s7.ci_run_id
        || result.run.attempt != s7.run_attempt
        || result.run.id == 0
        || result.run.attempt == 0
        || result.job.id != s7.job_id
        || result.job.id == 0
        || result.job.name != s7.job_name
        || result.job.name != expected.job_name
        || result.run.conclusion != "success"
        || result.job.conclusion != "success"
    {
        return Err(missing(
            "W2 identity, workflow or successful invocation differs",
        ));
    }
    if required_cases_sha256(expected.required)? != s7.required_cases_sha256 {
        return Err(missing("required cases digest differs"));
    }
    if result.counts != s7.counts
        || result.counts != counts(result.cases.iter())
        || result.counts.failed != 0
        || result.counts.ignored != 0
    {
        return Err(missing(
            "case counts disagree or include failed/ignored outcomes",
        ));
    }
    let targets: BTreeSet<_> = expected
        .required
        .iter()
        .map(|(target, _)| *target)
        .collect();
    if !result
        .cases
        .windows(2)
        .all(|pair| pair[0].pair() < pair[1].pair())
        || result.cases.iter().any(|case| {
            !text(&case.target) || !text(&case.case) || !targets.contains(case.target.as_str())
        })
    {
        return Err(missing(
            "cases must be strictly sorted and name only required targets",
        ));
    }
    for required in expected.required {
        let found = result
            .cases
            .binary_search_by(|case| case.pair().cmp(required));
        if !found.is_ok_and(|index| result.cases[index].outcome == Outcome::Ok) {
            return Err(missing("a required case is missing or not ok"));
        }
    }
    if !result
        .tested_executables
        .windows(2)
        .all(|pair| pair[0].target < pair[1].target)
        || result
            .tested_executables
            .iter()
            .any(|exe| !hex(&exe.sha256, 64))
        || result
            .tested_executables
            .iter()
            .map(|exe| exe.target.as_str())
            .collect::<BTreeSet<_>>()
            != targets
    {
        return Err(missing(
            "tested executables must match required targets once in order",
        ));
    }
    let run = raw_json(&read(&result.sources.run, MAX_JSON)?)?;
    if run["id"].as_u64() != Some(result.run.id)
        || run["run_attempt"].as_u64() != Some(result.run.attempt)
        || run["head_sha"].as_str() != Some(&result.head_sha)
        || run["conclusion"].as_str() != Some("success")
        || run["path"].as_str() != Some(&result.workflow.path)
        || run["repository"]["full_name"].as_str() != Some(&result.repository)
    {
        return Err(missing("raw run identity differs"));
    }
    if !matches!(run["event"].as_str(), Some("push" | "workflow_dispatch")) {
        return Err(missing("raw run event is not push or workflow_dispatch"));
    }
    let job = raw_json(&read(&result.sources.job, MAX_JSON)?)?;
    if job["id"].as_u64() != Some(result.job.id)
        || job["run_id"].as_u64() != Some(result.run.id)
        || job["run_attempt"].as_u64() != Some(result.run.attempt)
        || job["head_sha"].as_str() != Some(&result.head_sha)
        || job["name"].as_str() != Some(&result.job.name)
        || job["conclusion"].as_str() != Some("success")
    {
        return Err(missing("raw job identity differs"));
    }
    let log = read(&result.sources.log, MAX_LOG)?;
    if log.len() as u64 > MAX_LOG {
        return Err(missing("raw log exceeds its bound"));
    }
    let log = std::str::from_utf8(&log).map_err(|_| missing("raw log is not UTF-8"))?;
    verify_log(log, &result.cases, &targets, &result.tested_executables)
}

fn runner_line(line: &str) -> Option<&str> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let bytes = line.as_bytes();
    if bytes.len() < 21 {
        return None;
    }
    for (index, byte) in bytes.iter().take(19).enumerate() {
        let valid = match index {
            4 | 7 => *byte == b'-',
            10 => *byte == b'T',
            13 | 16 => *byte == b':',
            _ => byte.is_ascii_digit(),
        };
        if !valid {
            return None;
        }
    }
    let mut end = 19;
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        let start = end;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if start == end {
            return None;
        }
    }
    if bytes.get(end..end + 2) != Some(b"Z ") {
        return None;
    }
    line.get(end + 2..)
}

fn case_line(line: &str) -> Option<(&str, Outcome)> {
    let (name, outcome) = line.strip_prefix("test ")?.rsplit_once(" ... ")?;
    if !text(name) {
        return None;
    }
    Some((
        name,
        match outcome {
            "ok" => Outcome::Ok,
            "FAILED" => Outcome::Failed,
            "ignored" => Outcome::Ignored,
            _ => return None,
        },
    ))
}

fn result_line(line: &str) -> Result<(u64, u64, u64), ApiError> {
    let mut rest = line
        .strip_prefix("test result: ok. ")
        .ok_or_else(|| missing("log result is not ok"))?;
    let mut numbers = [0; 3];
    for (number, suffix) in numbers
        .iter_mut()
        .zip([" passed; ", " failed; ", " ignored; "])
    {
        let (digits, tail) = rest
            .split_once(suffix)
            .ok_or_else(|| missing("log result is malformed"))?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(missing("log result count is malformed"));
        }
        *number = digits
            .parse()
            .map_err(|_| missing("log result count overflows"))?;
        rest = tail;
    }
    Ok((numbers[0], numbers[1], numbers[2]))
}

fn verify_log(
    log: &str,
    cases: &[Case],
    targets: &BTreeSet<&str>,
    executables: &[Executable],
) -> Result<(), ApiError> {
    let mut seen = BTreeSet::new();
    let mut current = None;
    let mut observed = BTreeMap::new();
    let mut summary = None;
    let mut executable_seen = false;
    for line in log.split('\n').filter_map(runner_line) {
        if let Some(group) = line.strip_prefix("##[group]") {
            if current.is_some() {
                return Err(missing("target section is not closed before another group"));
            }
            let target = if group.starts_with("lib (") && group.ends_with(" named tests)") {
                "lib"
            } else if group != "lib" {
                group
            } else {
                continue;
            };
            if targets.contains(target) {
                if !seen.insert(target) {
                    return Err(missing("duplicate target log section"));
                }
                current = Some(target);
            }
        } else if line == "##[endgroup]" {
            if let Some(target) = current.take() {
                if !executable_seen {
                    return Err(missing("section tested executable is missing"));
                }
                let expected_cases = cases.iter().filter(|case| case.target == target);
                let expected_counts = counts(expected_cases.clone());
                let expected_cases: BTreeMap<_, _> = expected_cases
                    .map(|case| ((case.case.as_str(), case.outcome), 1u64))
                    .collect();
                if observed != expected_cases {
                    return Err(missing("section case multiset differs from W2"));
                }
                if summary
                    != Some((
                        expected_counts.passed,
                        expected_counts.failed,
                        expected_counts.ignored,
                    ))
                {
                    return Err(missing("section result is missing or differs from W2"));
                }
                observed.clear();
                summary = None;
                executable_seen = false;
            }
        } else if let Some(target) = current {
            if let Some(executable) = line.strip_prefix("tested-executable ") {
                let (named_target, sha256) = executable
                    .split_once(" sha256=")
                    .ok_or_else(|| missing("section tested executable is malformed"))?;
                if !hex(sha256, 64) {
                    return Err(missing("section tested executable hash is malformed"));
                }
                if named_target != target {
                    return Err(missing("section tested executable target differs"));
                }
                if executable_seen {
                    return Err(missing("duplicate section tested executable"));
                }
                if !executables
                    .iter()
                    .any(|exe| exe.target == target && exe.sha256 == sha256)
                {
                    return Err(missing("section tested executable hash differs from W2"));
                }
                executable_seen = true;
            } else if let Some(case) = case_line(line) {
                *observed.entry(case).or_insert(0u64) += 1;
            } else if line.starts_with("test result:")
                && summary.replace(result_line(line)?).is_some()
            {
                return Err(missing("duplicate section result"));
            }
        }
    }
    if current.is_some() || seen != *targets {
        return Err(missing("a target section is missing or unterminated"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "s7_tests.rs"]
mod tests;

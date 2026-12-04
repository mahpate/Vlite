//! The successor B of rule 11 in S3's section of
//! `dd009-s7-harness.md` (S3's request 13), shared by S7a's B01-B03 and B10
//! and S3's B04-B09. B is a disposable-v1 writer of the same authority, with
//! no control, on its own image root beside A's (section 1: ordinary A/B
//! cases share no image state). It starts once a transfer froze the base X
//! at E+1, and must reach S_B(E+1, H_B; X):
//!
//! - `LISTENING`, then `writer_archive_baseline_confirmed`;
//! - then, one request at a time, `GET /ready` 200, `GET
//!   /v1/vectors/{absent}` 404 `not_found`, each seed record 200 with its
//!   vector, and the designated `PUT` 204 with an `ETag`, whose `GET` is 200
//!   with that vector and that `ETag`; every answer carries exactly one
//!   `x-vlite-epoch`, equal to E+1;
//! - R_B present and Q_B absent: B's root holds exactly one attempt at E+1,
//!   claimed at E+1 and restored from X, as the server's offline reader reads
//!   it;
//! - and the record is S_B(E+1, H_B; X): serving at E+1 with B as its
//!   writer, its base still X, and H_B, B's head at E+1.
//!
//! Every oracle is exact (rule 2) and a pure function here, so the rows and
//! the self-tests share them.

use super::bootstrap::{AuthorityView, Head, Phase};
use super::fixture::{AuthorityFiles, Fixture};
use super::frames::clip;
use super::http::{DataPort, HttpObservation, RequestSpec};
use super::image_root;
use super::process::WriterProcess;
use super::{HarnessError, HarnessResult, Kind};
use serde_json::{Value, json};
use std::time::Instant;
use vlite::server::{AttemptOutcome, AttemptView};

/// Rule 11's probes.
#[derive(Clone, Debug, PartialEq)]
pub struct SuccessorProbes {
    /// An ID no row writes: 404 `not_found`.
    pub absent: u64,
    /// Records the base holds, read back with 200 and their vectors.
    pub seeds: Vec<(u64, Vec<f32>)>,
    /// The record B writes, and its vector.
    pub designated: u64,
    pub vector: Vec<f32>,
}

/// B at S_B.
#[derive(Debug)]
pub struct Successor {
    pub writer: WriterProcess,
    pub port: DataPort,
    /// The authority's files, with B's image root.
    pub files: AuthorityFiles,
    pub epoch: u64,
    /// X, the base B restored.
    pub base: Head,
    /// R_B: B's one attempt, claimed.
    pub attempt: AttemptView,
    /// S_B, as `authority show` read it once B reached it. A row compares
    /// a later `show` with it exactly.
    pub record: AuthorityView,
    /// H_B, B's head at E+1.
    pub head: Head,
}

/// X, the base a successor restores, from `authority show` after the
/// transfer: the record must be recovering, with no writer, and name a base.
pub fn successor_base(transferred: &AuthorityView) -> Result<Head, String> {
    if transferred.phase != Phase::Recovering {
        return Err(format!(
            "the authority is {} at E={}, not recovering",
            transferred.phase.name(),
            transferred.epoch
        ));
    }
    if transferred.writer_present {
        return Err(format!(
            "the authority already has a writer at E={}",
            transferred.epoch
        ));
    }
    transferred
        .base
        .clone()
        .ok_or_else(|| format!("the authority names no base at E={}", transferred.epoch))
}

/// Rule 2's exact oracle for one answer: `status`; the refusal's
/// `error.code`, or, for `code` `None`, a body that is no error; and
/// exactly one `x-vlite-epoch`, equal to `epoch`.
pub fn check_answer(
    what: &str,
    answer: &HttpObservation,
    status: u16,
    code: Option<&str>,
    epoch: u64,
) -> Result<(), String> {
    let id = &answer.request_id;
    let body = || clip(&String::from_utf8_lossy(&answer.body));
    if answer.status != status {
        return Err(format!(
            "{what} ({id}) answered {}, not {status}: {}",
            answer.status,
            body()
        ));
    }
    let error = serde_json::from_slice::<Value>(&answer.body)
        .ok()
        .and_then(|value| value.get("error").cloned());
    match (code, error) {
        (None, None) => {}
        (Some(code), Some(error)) if error["code"] == code => {}
        (None, Some(_)) => {
            return Err(format!(
                "{what} ({id}) succeeded with an error body: {}",
                body()
            ));
        }
        (Some(code), _) => {
            return Err(format!(
                "{what} ({id}) did not refuse with {code}: {}",
                body()
            ));
        }
    }
    let epochs: Vec<&str> = answer
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("x-vlite-epoch"))
        .map(|(_, value)| value.as_str())
        .collect();
    if epochs != [epoch.to_string()] {
        return Err(format!(
            "{what} ({id}) carried x-vlite-epoch {epochs:?}, not exactly {epoch}"
        ));
    }
    Ok(())
}

/// A record read back: its `id` is `id`, and its vector is exactly
/// `vector`, compared as `f32` bits.
pub fn check_record(
    what: &str,
    answer: &HttpObservation,
    id: u64,
    vector: &[f32],
) -> Result<(), String> {
    let request = &answer.request_id;
    let record: Value = serde_json::from_slice(&answer.body)
        .map_err(|error| format!("{what} ({request}) is not JSON: {error}"))?;
    if record["id"] != json!(id.to_string()) {
        return Err(format!(
            "{what} ({request}) read the record {}, not {id}",
            clip(&record["id"].to_string())
        ));
    }
    let read: Option<Vec<f32>> = record["vector"].as_array().and_then(|items| {
        items
            .iter()
            .map(|item| item.as_f64().map(|value| value as f32))
            .collect()
    });
    match read {
        Some(read)
            if read.len() == vector.len()
                && read
                    .iter()
                    .zip(vector)
                    .all(|(read, expected)| read.to_bits() == expected.to_bits()) =>
        {
            Ok(())
        }
        _ => Err(format!(
            "{what} ({request}) read the vector {}, not {vector:?}",
            clip(&record["vector"].to_string())
        )),
    }
}

/// The one strong `ETag` of an answer.
pub fn strong_etag(what: &str, answer: &HttpObservation) -> Result<String, String> {
    let tags: Vec<&str> = answer
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("etag"))
        .map(|(_, value)| value.as_str())
        .collect();
    match tags.as_slice() {
        [tag] if tag.len() > 2 && tag.starts_with('"') && tag.ends_with('"') => {
            Ok((*tag).to_owned())
        }
        _ => Err(format!(
            "{what} ({}) carried the ETags {tags:?}, not one strong tag",
            answer.request_id
        )),
    }
}

/// The designated record read back after its `PUT`: the `GET`'s record is
/// `id` with exactly `vector`, and both answers carry one strong `ETag`,
/// the same one.
pub fn check_read_back(
    what: &str,
    put: &HttpObservation,
    get: &HttpObservation,
    id: u64,
    vector: &[f32],
) -> Result<(), String> {
    check_record(what, get, id, vector)?;
    let written = strong_etag(what, put)?;
    let read = strong_etag(what, get)?;
    if read != written {
        return Err(format!(
            "{what} ({}) carried the ETag {read}, not the PUT's {written}",
            get.request_id
        ));
    }
    Ok(())
}

/// R_B and no Q_B: exactly one attempt on B's root at `epoch`, claimed at
/// `epoch`, and restored from `base`.
pub fn check_attempt(
    attempts: &[AttemptView],
    epoch: u64,
    base: &Head,
) -> Result<AttemptView, String> {
    let [attempt] = attempts else {
        return Err(format!(
            "B's root holds {} attempts at E={epoch}, not one",
            attempts.len()
        ));
    };
    match &attempt.outcome {
        AttemptOutcome::Claimed(claim) if claim.claim_epoch == epoch => {}
        AttemptOutcome::Claimed(claim) => {
            return Err(format!(
                "B's attempt {} was claimed at E={}, not {epoch}",
                attempt.nonce, claim.claim_epoch
            ));
        }
        outcome => {
            return Err(format!(
                "B's attempt {} is not claimed: {outcome:?}",
                attempt.nonce
            ));
        }
    }
    let restored = (
        attempt.base_set_id.as_str(),
        attempt.base_epoch,
        attempt.base_sequence,
    );
    let frozen = (base.set_id.as_str(), base.epoch, base.sequence);
    if restored != frozen {
        return Err(format!(
            "B's attempt {} restored {restored:?}, not X {frozen:?}",
            attempt.nonce
        ));
    }
    Ok(attempt.clone())
}

/// S_B(E+1, H_B; X): `served`, read once B reached its baseline, is the
/// record `transferred` named, now serving at the same epoch with a writer,
/// with the same identity and profile, its base still X, and a head at that
/// epoch, H_B, which it returns.
pub fn check_serving(transferred: &AuthorityView, served: &AuthorityView) -> Result<Head, String> {
    let epoch = transferred.epoch;
    let checks = [
        (
            served.installation_id == transferred.installation_id
                && served.scope_id == transferred.scope_id
                && served.lineage == transferred.lineage
                && served.writer_profile == transferred.writer_profile,
            "the identity or the profile changed",
        ),
        (served.epoch == epoch, "the epoch moved"),
        (served.phase == Phase::Serving, "the record is not serving"),
        (served.writer_present, "the record names no writer"),
        (served.base == transferred.base, "the base is not X"),
    ];
    if let Some((_, why)) = checks.iter().find(|(held, _)| !held) {
        return Err(format!("S_B at E={epoch}: {why}"));
    }
    match &served.head {
        Some(head) if head.epoch == epoch => Ok(head.clone()),
        Some(head) => Err(format!(
            "S_B at E={epoch}: the head is at E={}, not B's",
            head.epoch
        )),
        None => Err(format!("S_B at E={epoch}: the record names no head")),
    }
}

impl Fixture {
    /// Starts B (`label`) on its own image root `root` beside A's, at the
    /// epoch `transferred` names, and returns it at S_B, or the first oracle
    /// it failed. `transferred` is `authority show` after the transfer; B's
    /// record is read as the operator `show-<label>`. `deadline` bounds B's
    /// waits and calls; a row that starts B while A is parked keeps it
    /// inside the control timeout (rule 6). Nothing is started when
    /// `transferred` names no base to restore, or `root` cannot be created
    /// new.
    pub fn start_successor(
        &mut self,
        label: &str,
        files: &AuthorityFiles,
        root: &str,
        transferred: &AuthorityView,
        probes: &SuccessorProbes,
        deadline: Instant,
    ) -> HarnessResult<Successor> {
        let base = successor_base(transferred).map_err(|why| {
            HarnessError::new(
                Kind::Fixture,
                format!("successor {label}: {why}; nothing was started"),
            )
        })?;
        let files = files.writer_root(root)?;
        let mut writer = self.spawn_writer(label, files.disposable())?;
        let epoch = transferred.epoch;
        let pid = writer.pid();
        let failed = |why: String| {
            HarnessError::new(
                Kind::Protocol,
                format!("successor {label} at E={epoch}: {why}"),
            )
            .with_pid(pid)
        };
        let port = writer.wait_listening(deadline)?;
        writer.wait_event(deadline, "writer_archive_baseline_confirmed", |_| true)?;
        let ready = port.call(&RequestSpec::get("/ready"), deadline)?;
        check_answer("GET /ready", &ready, 200, None, epoch).map_err(failed)?;
        let absent = format!("/v1/vectors/{}", probes.absent);
        let answer = port.call(&RequestSpec::get(&absent), deadline)?;
        check_answer(
            &format!("GET {absent}"),
            &answer,
            404,
            Some("not_found"),
            epoch,
        )
        .map_err(failed)?;
        for (id, vector) in &probes.seeds {
            let path = format!("/v1/vectors/{id}");
            let what = format!("GET {path}");
            let answer = port.call(&RequestSpec::get(&path), deadline)?;
            check_answer(&what, &answer, 200, None, epoch)
                .and_then(|()| check_record(&what, &answer, *id, vector))
                .map_err(failed)?;
        }
        let path = format!("/v1/vectors/{}", probes.designated);
        let put = port.call(
            &RequestSpec::put_json(&path, &json!({ "vector": probes.vector })),
            deadline,
        )?;
        check_answer(&format!("PUT {path}"), &put, 204, None, epoch).map_err(failed)?;
        let what = format!("GET {path}");
        let get = port.call(&RequestSpec::get(&path), deadline)?;
        check_answer(&what, &get, 200, None, epoch)
            .and_then(|()| check_read_back(&what, &put, &get, probes.designated, &probes.vector))
            .map_err(failed)?;
        let attempts = image_root::attempts(&files, &transferred.lineage, epoch)?;
        let attempt = check_attempt(&attempts, epoch, &base).map_err(failed)?;
        let record = self.show(&format!("show-{label}"), &files)?;
        let head = check_serving(transferred, &record).map_err(failed)?;
        Ok(Successor {
            writer,
            port,
            files,
            epoch,
            base,
            attempt,
            record,
            head,
        })
    }
}

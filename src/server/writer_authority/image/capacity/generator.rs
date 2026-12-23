//! DD-009 S8: a capacity file regenerated from its approved record and its
//! measurement manifest line, byte for byte as the harness generator
//! `ConvertTo-VLiteS8CapacityFile` writes it (M:462-504), so a reader can
//! compare an admitted capacity file with the bytes its inputs determine.
//! `M` is `deploy/azure-container-apps/ha/s8-capacity.ps1` at 0f8e4572.
//!
//! The record (M:306-345) and the manifest (M:225-254, bound to the only
//! platform the harness maps, M:213-223) are checked with the harness's
//! rules in its order. A refusal is the harness's message after
//! `s8_capacity_refused: `, except that serde rejects every shape fault while
//! parsing: the harness's JSON syntax, string, escape and duplicate-key
//! refusals (M:72-162), its object-field and unknown-field refusals
//! (M:172-182 at M:229, M:232, M:242, M:308-309, M:326), and its numeric
//! token and u64 token/range refusals (M:36-51 at M:244-248, M:321-331) are
//! each `record shape` or `measurement shape`, and a shape fault refuses
//! before any value rule. Every string the output carries is drawn from an
//! alphabet no JSON encoder escapes, so serde's compact encoding of the
//! harness's member order is the harness's bytes.
//!
//! Harness rules not here: the product-test-profile refusal (M:279-304,
//! M:318-320) scans the checkout's Rust sources, so it stays in the harness;
//! the record's approval hash (M:366-367) and the manifest's binding to the
//! image binary's hash (M:263-265) need inputs this does not take; and the
//! validation-provenance checks (M:464-480) guard harness objects between
//! validation and encoding, while here one call parses, checks and encodes
//! the same bytes. The harness hashes the one nonempty line of a task log
//! (M:259-268); this takes that line, so an empty line, or one with a CR or
//! LF, refuses as `measurement line count`.

use serde::{Deserialize, Serialize};

use super::{
    CAPACITY_SCHEMA, MAX_CAPACITY_FILE_BYTES, MAX_LEDGER_BYTES, Platform, RestoreEnvelope, digest,
    hex, identifier,
};
use crate::server::cloud_backup::RESTORE_SPACE_MARGIN;

pub(in crate::server) const RECORD_SCHEMA: &str = "vlite.s8-capacity-record/1";
pub(in crate::server) const MEASUREMENT_SCHEMA: &str = "vlite.writer-image-measurement/1";
/// M:213-216, `linux/amd64` in Rust's spelling.
const OS: &str = "linux";
const ARCHITECTURE: &str = "x86_64";
/// M:315, matched case-insensitively as PowerShell's `-match` does.
const FIXTURE_PREFIXES: [&str; 2] = ["s7-harness-fixture", "s8-fixture"];
const FILESYSTEMS: [&str; 5] = ["ext4", "xfs", "tmpfs", "overlay", "btrfs"];
pub(in crate::server::writer_authority) const MIN_OVERHEAD_BYTES: u64 = 2 * MAX_LEDGER_BYTES;

/// The harness's `-AllowFixture` (M:315), which only the golden test uses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fixtures {
    Refuse,
    #[cfg(test)]
    Allow,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: String,
    measurement_profile_id: String,
    budget_bytes: u64,
    overhead_bytes: u64,
    free_reserve_bytes: u64,
    /// Checked as a u64 like every record number, never carried (M:490-500).
    largest_spool_bytes: u64,
    restore_envelope: RestoreEnvelope,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Measurement {
    schema: String,
    platform: Platform,
    volume: Volume,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Volume {
    measured: String,
    total_bytes: u64,
    available_bytes: u64,
    total_inodes: u64,
    available_inodes: u64,
}

/// M:490-500: the declaration order is the output order.
#[derive(Serialize)]
struct CapacityDocument<'a> {
    schema: &'static str,
    writer_profile: &'static str,
    measurement_profile_id: &'a str,
    measurement_sha256: String,
    platform: &'a Platform,
    budget_bytes: u64,
    overhead_bytes: u64,
    free_reserve_bytes: u64,
    restore_envelope: &'a RestoreEnvelope,
}

/// The capacity file the harness generator emits for this approved record and measurement manifest line, byte for byte; fixture profile IDs refuse.
pub(in crate::server) fn generate(
    record: &[u8],
    measurement_line: &[u8],
) -> Result<Vec<u8>, &'static str> {
    generate_with(record, measurement_line, Fixtures::Refuse)
}

/// What the probe measured free on the volume, from a manifest line
/// [`generate`] accepts, with the same refusals (decision 41: D9's mode (a)
/// admits the restore's peak on a fresh volume of this size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) struct MeasuredVolume {
    pub available_bytes: u64,
    pub available_inodes: u64,
}

pub(in crate::server) fn measured_volume(
    measurement_line: &[u8],
) -> Result<MeasuredVolume, &'static str> {
    let volume = read_measurement(measurement_line)?.volume;
    Ok(MeasuredVolume {
        available_bytes: volume.available_bytes,
        available_inodes: volume.available_inodes,
    })
}

fn generate_with(
    record: &[u8],
    measurement_line: &[u8],
    fixtures: Fixtures,
) -> Result<Vec<u8>, &'static str> {
    let record = read_record(record, fixtures)?;
    encode(&record, measurement_line)
}

/// Keep the separate spool ceiling for the encrypted trial. It is not
/// encoded in the historical S8 capacity document.
pub(in crate::server::writer_authority) fn trial(
    record: &[u8],
    measurement_line: &[u8],
) -> Result<(Vec<u8>, u64, MeasuredVolume), &'static str> {
    let record = read_record(record, Fixtures::Refuse)?;
    let measurement = read_measurement(measurement_line)?;
    let volume = &measurement.volume;
    if volume.measured != "root" {
        return Err("encrypted trial requires a measured root");
    }
    Ok((
        encode_for(&record, measurement_line, &measurement.platform)?,
        record.largest_spool_bytes,
        MeasuredVolume {
            available_bytes: volume.available_bytes,
            available_inodes: volume.available_inodes,
        },
    ))
}

fn encode(record: &Record, measurement_line: &[u8]) -> Result<Vec<u8>, &'static str> {
    let measurement = read_measurement(measurement_line)?;
    encode_for(record, measurement_line, &measurement.platform)
}

fn encode_for(
    record: &Record,
    measurement_line: &[u8],
    platform: &Platform,
) -> Result<Vec<u8>, &'static str> {
    let document = CapacityDocument {
        schema: CAPACITY_SCHEMA,
        writer_profile: "disposable-v1",
        measurement_profile_id: &record.measurement_profile_id,
        measurement_sha256: digest(measurement_line),
        platform,
        budget_bytes: record.budget_bytes,
        overhead_bytes: record.overhead_bytes,
        free_reserve_bytes: record.free_reserve_bytes,
        restore_envelope: &record.restore_envelope,
    };
    // Unreachable: serializing strings and integers into a Vec cannot fail.
    let mut bytes = serde_json::to_vec(&document).map_err(|_| "capacity file encoding")?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_CAPACITY_FILE_BYTES {
        return Err("capacity file size");
    }
    Ok(bytes)
}

/// M:306-345, after M:368-369's UTF-8 decoding.
fn read_record(bytes: &[u8], fixtures: Fixtures) -> Result<Record, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "record UTF8")?;
    let record: Record = serde_json::from_str(text).map_err(|_| "record shape")?;
    if record.schema != RECORD_SCHEMA {
        return Err("record schema");
    }
    let profile = &record.measurement_profile_id;
    if !identifier(profile) {
        return Err("measurement_profile_id syntax");
    }
    if fixtures == Fixtures::Refuse
        && FIXTURE_PREFIXES.iter().any(|prefix| {
            profile
                .get(..prefix.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        })
    {
        return Err("measurement_profile_id fixture");
    }
    let envelope = &record.restore_envelope;
    if record.budget_bytes == 0 {
        return Err("budget_bytes zero");
    }
    if envelope.additional_peak_inodes == 0 {
        return Err("additional_peak_inodes zero");
    }
    if envelope.max_restored_bytes < envelope.max_database_bytes {
        return Err("max_restored_bytes floor");
    }
    if record.overhead_bytes < MIN_OVERHEAD_BYTES {
        return Err("overhead_bytes floor");
    }
    let need = add(
        envelope.max_database_bytes,
        envelope.max_replay_segment_bytes,
    )?;
    let need = need.checked_mul(2).ok_or("u64 multiplication overflow")?;
    let need = add(need, envelope.max_bundle_bytes)?;
    let need = add(need, RESTORE_SPACE_MARGIN)?;
    if envelope.additional_peak_bytes < need {
        return Err("additional_peak_bytes floor");
    }
    Ok(record)
}

/// M:259-267 and M:225-254 for the one line the harness hashes.
fn read_measurement(line: &[u8]) -> Result<Measurement, &'static str> {
    if line.is_empty() || line.iter().any(|b| matches!(b, b'\r' | b'\n')) {
        return Err("measurement line count");
    }
    let text = std::str::from_utf8(line).map_err(|_| "measurement UTF8")?;
    let measurement: Measurement = serde_json::from_str(text).map_err(|_| "measurement shape")?;
    if measurement.schema != MEASUREMENT_SCHEMA {
        return Err("measurement schema");
    }
    let platform = &measurement.platform;
    if platform.os != OS || platform.architecture != ARCHITECTURE {
        return Err("measurement platform binding");
    }
    if !hex(&platform.binary_sha256, 64) {
        return Err("SHA256 syntax");
    }
    if !FILESYSTEMS.contains(&platform.filesystem.as_str())
        && !platform.filesystem.strip_prefix("0x").is_some_and(|magic| {
            !magic.is_empty()
                && magic
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err("filesystem spelling");
    }
    let volume = &measurement.volume;
    if volume.measured != "root" && volume.measured != "parent" {
        return Err("measured directory");
    }
    if volume.total_bytes == 0
        || volume.total_inodes == 0
        || volume.available_bytes > volume.total_bytes
        || volume.available_inodes > volume.total_inodes
    {
        return Err("volume counts");
    }
    Ok(measurement)
}

fn add(left: u64, right: u64) -> Result<u64, &'static str> {
    left.checked_add(right).ok_or("u64 addition overflow")
}

#[cfg(test)]
mod tests;

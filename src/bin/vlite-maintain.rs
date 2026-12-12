use std::error::Error;
use std::ffi::OsString;
use std::process::ExitCode;
use vlite::maintenance::{self, Inspection};

macro_rules! usage {
    () => {
        "usage: vlite-maintain inspect SOURCE | backup SOURCE DESTINATION | \
restore BACKUP DESTINATION | compact SOURCE DESTINATION | upgrade SOURCE DESTINATION | \
verify PATH | drill BACKUP WORKDIR | compact-identity-preserving FROZEN_SOURCE \
STAGING_DIRECTORY CANDIDATE --acknowledge-history-truncation"
    };
}

const USAGE: &str = concat!(
    usage!(),
    " | enable-graph SOURCE DESTINATION | strip-graph SOURCE DESTINATION --confirm-graph-data-loss"
);

fn print_report(report: &Inspection) {
    println!(
        "format_version={} dimensions={} live_records={} commits={} file_bytes={} valid_bytes={} incomplete_tail_bytes={}",
        report.format_version,
        report.dimensions,
        report.live_records,
        report.commits,
        report.file_bytes,
        report.valid_bytes,
        report.incomplete_tail_bytes
    );
}

fn run_with_args(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let action = args.first().and_then(|action| action.to_str());
    match (action, args.len()) {
        (Some("inspect"), 2) => {
            let report = maintenance::inspect(&args[1])?;
            print_report(&report);
            if report.incomplete_tail_bytes != 0 {
                return Err("incomplete tail detected; no data was modified".into());
            }
        }
        (Some("backup"), 3) => print_report(&maintenance::backup(&args[1], &args[2])?),
        (Some("restore"), 3) => print_report(&maintenance::restore(&args[1], &args[2])?),
        (Some("compact"), 3) => {
            let report = maintenance::compact(&args[1], &args[2])?;
            println!(
                "source_bytes={} source_commits={}",
                report.source.file_bytes, report.source.commits
            );
            print_report(&report.output);
        }
        (Some("upgrade"), 3) => {
            let report = maintenance::upgrade(&args[1], &args[2])?;
            println!(
                "source_format_version={} source_bytes={}",
                report.source.format_version, report.source.file_bytes
            );
            print_report(&report.output);
        }
        (Some("verify"), 2) => {
            let report = maintenance::verify(&args[1])?;
            print_report(&report.inspection);
            println!("bytes={} crc32={:08x}", report.bytes, report.crc32);
        }
        (Some("drill"), 3) => {
            let report = maintenance::drill(&args[1], &args[2])?;
            print_report(&report.backup);
            println!(
                "drill=passed collections={} probes={}",
                report.collections, report.probes
            );
        }
        (Some("enable-graph"), 3) => {
            let report = maintenance::enable_graph(&args[1], &args[2], None)?;
            println!(
                "source_format_version={} source_bytes={}",
                report.source.format_version, report.source.file_bytes
            );
            print_report(&report.output);
        }
        (Some("strip-graph"), 3 | 4) => {
            // Without the flag the library refuses (confirm_graph_data_loss).
            let confirm = match args.get(3) {
                None => false,
                Some(flag) if flag == "--confirm-graph-data-loss" => true,
                Some(_) => return Err(USAGE.into()),
            };
            let report = maintenance::strip_graph(&args[1], &args[2], None, confirm)?;
            println!(
                "removed_graphs={} removed_nodes={} removed_edges={} removed_attachments={}",
                report.removed.graphs,
                report.removed.nodes,
                report.removed.edges,
                report.removed.attachments
            );
            print_report(&report.compaction.output);
        }
        (Some("compact-identity-preserving"), 4) => {
            return Err(
                "history_ack_required: pass --acknowledge-history-truncation after reviewing the history loss"
                    .into(),
            );
        }
        (Some("compact-identity-preserving"), 5) => {
            if args[4] != "--acknowledge-history-truncation" {
                return Err(USAGE.into());
            }
            let report =
                maintenance::compact_identity_preserving(&args[1], &args[2], &args[3], true)?;
            println!(
                "identity_preserving_compaction=verified lineage={} sequence={} history_floor_sequence={}",
                report.lineage, report.sequence, report.history_floor_sequence
            );
            println!(
                "source_bytes={} candidate_bytes={} bytes_reclaimed={}",
                report.source_bytes, report.candidate_bytes, report.bytes_reclaimed
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    run_with_args(&args)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAIL: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use vlite::Database;

    fn as_args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn identity_preserving_command_requires_history_acknowledgement() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("frozen.vlite");
        Database::create(&source, 2).unwrap().close().unwrap();

        let args = vec![
            OsString::from("compact-identity-preserving"),
            source.into_os_string(),
            dir.path().join("staging").into_os_string(),
            dir.path().join("candidate.vlite").into_os_string(),
        ];
        let error = run_with_args(&args).unwrap_err();
        assert!(error.to_string().contains("history_ack_required"));
        assert!(!dir.path().join("staging").exists());
        assert!(!dir.path().join("candidate.vlite").exists());
    }

    #[test]
    fn identity_preserving_command_creates_a_verified_smaller_candidate() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("frozen.vlite");
        let mut db = Database::create(&source, 2).unwrap();
        let payload = vec![b'x'; 4096];
        for id in 1..=64 {
            db.put(id, &[id as f32, 1.0], &payload).unwrap();
        }
        for id in 1..64 {
            db.delete(id).unwrap();
        }
        db.close().unwrap();

        let args = as_args(&[
            "compact-identity-preserving",
            source.to_str().unwrap(),
            dir.path().join("staging").to_str().unwrap(),
            dir.path().join("candidate.vlite").to_str().unwrap(),
            "--acknowledge-history-truncation",
        ]);
        run_with_args(&args).unwrap();
        let candidate = Database::open(dir.path().join("candidate.vlite")).unwrap();
        assert_eq!(candidate.len(), 1);
        assert_eq!(candidate.get(64).unwrap().unwrap().payload, payload);
    }
}

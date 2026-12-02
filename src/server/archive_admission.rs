//! DD-009 S3: archive authorization separated from data admission, and the
//! strict unarchived budget, for the opt-in disposable-writer profile only.
//!
//! A writer is disposable only when S2 enrolled its startup attempt
//! (`AttemptIdentity`) and its archive policy carries a complete
//! `disposable_writer` budget; either one without the other refuses
//! startup. Every other writer is `Legacy` and keeps its behaviour.
#![cfg_attr(not(test), allow(dead_code))]

use super::super::backup_policy::{Policy, check_writer_target};
use super::attempt::AttemptIdentity;

/// The operator's unarchived budget: committed frames and their encoded
/// log bytes after the verified archived position. No default exists (S8
/// measures the values); zero admits no unarchived frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    pub commits: u64,
    pub bytes: u64,
}

/// The writer profile of one startup. Built once per startup, so the
/// variant sizes do not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    /// Every writer S2 did not enroll: behaviour unchanged.
    Legacy,
    /// A DD-009 disposable writer: S2's attempt plus the policy budget.
    Disposable {
        identity: AttemptIdentity,
        budget: Budget,
    },
}

/// Binds S2's enrollment evidence to the writer archive policy. A budget
/// alone never converts a writer, and an enrolled attempt without a complete
/// budget, archiving or a matching target never starts. Called once per
/// startup, before the writer fence is built, so the settings are immutable
/// for the attempt before any data latch can open.
pub(crate) fn bind(
    enrollment: Option<AttemptIdentity>,
    policy: Option<&Policy>,
) -> Result<Profile, String> {
    let invalid = |message: &str| format!("invalid_arguments: archive_policy_invalid: {message}");
    let budget = policy.and_then(|policy| policy.disposable_writer);
    match (enrollment, policy, budget) {
        (None, _, None) => Ok(Profile::Legacy),
        (None, _, Some(_)) => Err(invalid(
            "disposable_writer needs a DD-009 disposable writer enrollment",
        )),
        (Some(_), None, _) => Err(invalid(
            "a DD-009 disposable writer needs an archive policy file",
        )),
        (Some(_), Some(_), None) => Err(invalid(
            "a DD-009 disposable writer needs disposable_writer.max_unarchived_commits and max_unarchived_bytes",
        )),
        (Some(identity), Some(policy), Some(budget)) => {
            policy.validate().map_err(|message| invalid(&message))?;
            check_writer_target(&policy.target, &identity.target)
                .map_err(|error| format!("{}: {}", error.code, error.message))?;
            Ok(Profile::Disposable {
                identity,
                budget: Budget {
                    commits: budget.max_unarchived_commits,
                    bytes: budget.max_unarchived_bytes,
                },
            })
        }
    }
}

#[cfg(test)]
pub(in crate::server) mod tests {
    use super::super::attempt::AttemptNonce;
    use super::*;
    use crate::server::authority::Claim;
    use serde_json::{Value, json};

    pub(in crate::server) fn target() -> Value {
        json!({"account":"vlitebackup","container":"vlite-data",
            "coordination_container":"vlite-meta","prefix":"vlite/prod/"})
    }

    pub(in crate::server) fn identity() -> AttemptIdentity {
        AttemptIdentity {
            installation_id: "0123456789abcdef".into(),
            scope_id: "tenant-a".into(),
            lineage: "00000000000000aa".into(),
            target: serde_json::from_value(target()).unwrap(),
            epoch: 3,
            writer_id: "0123456789abcdef0123456789abcdef".into(),
            attempt: AttemptNonce::new([7; 16]),
        }
    }

    fn claim(identity: &AttemptIdentity) -> Claim {
        Claim {
            writer_id: identity.writer_id.clone(),
            epoch: identity.epoch,
            revision: "a".repeat(32),
        }
    }

    pub(in crate::server) fn budget(commits: u64, bytes: u64) -> Value {
        json!({"max_unarchived_commits": commits, "max_unarchived_bytes": bytes})
    }

    fn policy(budget: Option<Value>) -> Policy {
        let mut value = json!({"target": target(), "enabled": true, "drill_every": 0,
            "archive": {"enabled": true, "interval_secs": 60}});
        if let Some(budget) = budget {
            value["disposable_writer"] = budget;
        }
        serde_json::from_value(value).unwrap()
    }

    /// DD-009 S3 (a): the budget alone never converts a writer, and an
    /// enrolled attempt without a complete budget never starts.
    #[test]
    fn disposable_profile_needs_both_enrollment_and_budget() {
        let legacy = policy(None);
        let budgeted = policy(Some(budget(5, 4096)));
        assert_eq!(bind(None, None).unwrap(), Profile::Legacy);
        assert_eq!(bind(None, Some(&legacy)).unwrap(), Profile::Legacy);
        assert_eq!(
            bind(Some(identity()), Some(&budgeted)).unwrap(),
            Profile::Disposable {
                identity: identity(),
                budget: Budget {
                    commits: 5,
                    bytes: 4096
                },
            }
        );
        assert_eq!(
            bind(Some(identity()), Some(&policy(Some(budget(0, 0))))).unwrap(),
            Profile::Disposable {
                identity: identity(),
                budget: Budget {
                    commits: 0,
                    bytes: 0
                },
            }
        );
        for (enrollment, policy, why) in [
            (None, Some(&budgeted), "a budget without enrollment"),
            (Some(identity()), None, "an enrollment without a policy"),
            (
                Some(identity()),
                Some(&legacy),
                "an enrollment without a budget",
            ),
        ] {
            let error = bind(enrollment, policy).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments: archive_policy_invalid: "),
                "{why}: {error}"
            );
        }
        let mut elsewhere = identity();
        elsewhere.target.prefix = "vlite/other/".into();
        let error = bind(Some(elsewhere), Some(&budgeted)).unwrap_err();
        assert!(
            error.starts_with("writer_authority_target_mismatch: "),
            "{error}"
        );
    }

    /// DD-009 S3 (a): S3 consumes S2's identity as evidence and refuses one
    /// that is malformed or does not name the claim (never a synthesized E).
    #[test]
    fn attempt_identity_must_be_well_formed_and_name_the_claim() {
        let good = identity();
        good.check(&claim(&good)).unwrap();
        let mut cases: Vec<(&str, AttemptIdentity, Claim)> = Vec::new();
        let mut push = |why, change: &dyn Fn(&mut AttemptIdentity, &mut Claim)| {
            let (mut identity, mut claim) = (identity(), claim(&identity()));
            change(&mut identity, &mut claim);
            cases.push((why, identity, claim));
        };
        push("zero nonce", &|i, _| i.attempt = AttemptNonce::new([0; 16]));
        push("epoch zero", &|i, c| {
            i.epoch = 0;
            c.epoch = 0;
        });
        push("E differs from the claim", &|i, _| i.epoch = 4);
        push("writer differs from the claim", &|i, _| {
            i.writer_id = "f".repeat(32);
        });
        push("short lineage", &|i, _| i.lineage = "00aa".into());
        push("uppercase lineage", &|i, _| {
            i.lineage = "00000000000000AA".into()
        });
        push("short writer", &|i, c| {
            i.writer_id = "abc".into();
            c.writer_id = "abc".into();
        });
        push("empty installation", &|i, _| i.installation_id.clear());
        push("bad scope", &|i, _| i.scope_id = "tenant/a".into());
        push("invalid target", &|i, _| i.target.account = "Bad".into());
        for (why, identity, claim) in cases {
            assert!(identity.check(&claim).is_err(), "{why}");
        }
    }
}

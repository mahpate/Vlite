//! DD-009 E7, packet K's backend tests. Item 0 pins the scaffold: there is
//! no verified construction yet. Packet K replaces this with its red-first
//! backend interleavings and mutants (`dd009-e7-scope.md`).

use super::*;
use crate::server::reader_apply::enrollment::{self, Expect};

#[test]
fn item0_the_backend_has_no_verified_construction_yet() {
    let (env, _, bytes) = enrollment::tests::fixture();
    let verified = enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
    let binding = Binding {
        operation: "operation".into(),
        lifecycle_generation: 1,
        epoch: verified.target().epoch,
        writer: verified.target().writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        binding_generation: verified.target().memory_binding_generation,
        authority: Authority::ReaderEnrollment(ObjectRef {
            name: "enrollment.json".into(),
            sha256: "0".repeat(64),
            etag: "etag".into(),
        }),
    };
    assert_eq!(
        Backend::verified(&env.sets, &verified, &binding).err(),
        Some(ClosureError::Unavailable(UNWIRED))
    );
}

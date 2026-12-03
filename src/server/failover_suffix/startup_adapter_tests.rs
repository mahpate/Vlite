//! DD-009 E7, packet S's tests. Item 0 pins the scaffold: the claim
//! refuses `qualification_missing`. Packet S replaces this with its
//! red-first tests and mutants (`dd009-e7-scope.md`).

use super::*;
use crate::server::tenant_provisioning::landed_fixture::Landed;

#[test]
fn item0_the_startup_scaffold_refuses() {
    let lab = Landed::new();
    assert!(matches!(
        StartupAdapter::unwired().claim(lab.landed()),
        Err(PortError::Refused(error)) if error.code == "qualification_missing"
    ));
}

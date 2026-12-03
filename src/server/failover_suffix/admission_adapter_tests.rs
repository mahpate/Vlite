//! DD-009 E7, packet A (S3 B2): the production admission port is S3's
//! existing `writer_fence::admission_record::Adapter`. There is no
//! duplicate adapter. Its construction takes the route binding generation
//! from the trusted plan and profile, never L or the route generation A.
//!
//! Item 0 pins only that it is E5's `AdmissionPort`. Packet A, after S3's
//! mandatory-port flip, replaces this with its red-first composition tests
//! with packet S's claim (`dd009-e7-scope.md`).

use super::driver::AdmissionPort;
use crate::server::writer_fence::admission_record::Adapter;

#[test]
fn item0_the_admission_port_is_s3s_adapter() {
    fn admission_port<P: AdmissionPort>() {}
    admission_port::<Adapter>();
}

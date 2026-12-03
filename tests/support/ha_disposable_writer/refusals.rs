//! The typed startup refusals the S7 rows assert (decision 22(c)): each code
//! with the HTTP status its refusal line carries. A row compares a refused
//! start with one of these exactly, as
//! `assert_eq!(reported(&error), WRITER_AUTHORITY_CLAIMED.expected())`.
//! `row_refusals_match_the_servers_refusal_lines` checks every pair in
//! [`ROW_REFUSALS`] against the server's own `WriterAuthority::refusal_line`,
//! the line the binary prints, so a row that needs another code adds it here
//! and is checked too. The harness doc's "Startup refusals the rows assert"
//! names who refuses each one.

use super::{HarnessError, Kind};

/// One typed startup refusal: its exact code and HTTP status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub status: u16,
}

/// R02's B: the record is already claimed, so B refuses before it allocates
/// (decision 22(f)).
pub const WRITER_AUTHORITY_CLAIMED: Refusal = Refusal {
    code: "writer_authority_claimed",
    status: 409,
};

/// B03's A, R01's loser and both of R03's stale claims: the claim lost its
/// compare-and-swap.
pub const WRITER_AUTHORITY_CONFLICT: Refusal = Refusal {
    code: "writer_authority_conflict",
    status: 409,
};

/// B04's A, until the coordinator re-freezes B04: a transfer during its
/// pre-bind park, so the archive policy's ownership check at startup finds
/// the authority moved, and the start refuses before it binds.
pub const WRITER_AUTHORITY_UNAVAILABLE: Refusal = Refusal {
    code: "writer_authority_unavailable",
    status: 503,
};

/// N01's B: its create-new attempt collided (S2d review G6), and the occupied
/// bytes are kept.
pub const WRITER_IMAGE_ATTEMPT_EXISTS: Refusal = Refusal {
    code: "writer_image_attempt_exists",
    status: 409,
};

/// F01's and F02's A: the volume filled during the download or the replay.
pub const WRITER_IMAGE_SPACE_INSUFFICIENT: Refusal = Refusal {
    code: "writer_image_space_insufficient",
    status: 507,
};

/// S7b's self-test: the record names no base to restore.
pub const WRITER_IMAGE_BASE_MISSING: Refusal = Refusal {
    code: "writer_image_base_missing",
    status: 409,
};

/// Every refusal above, in the harness doc's order.
pub const ROW_REFUSALS: [Refusal; 6] = [
    WRITER_AUTHORITY_CLAIMED,
    WRITER_AUTHORITY_CONFLICT,
    WRITER_AUTHORITY_UNAVAILABLE,
    WRITER_IMAGE_ATTEMPT_EXISTS,
    WRITER_IMAGE_SPACE_INSUFFICIENT,
    WRITER_IMAGE_BASE_MISSING,
];

impl Refusal {
    /// What a start refused this way reports, to compare with [`reported`].
    pub fn expected(self) -> (Kind, Option<&'static str>, Option<u16>) {
        (Kind::Refused, Some(self.code), Some(self.status))
    }
}

/// What `error` reports: its kind, code and status.
pub fn reported(error: &HarnessError) -> (Kind, Option<&str>, Option<u16>) {
    (error.kind(), error.code(), error.status())
}

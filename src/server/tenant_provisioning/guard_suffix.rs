//! DD-009 E7, packet R: the lifecycle guard's fence-aware handoff for the
//! suffix.
//!
//! Packet R's helper behind E5's `HandoffPort`
//! (`failover_suffix/route_adapter.rs`) goes here, with its version
//! envelope:
//! - it reads the guard and its version first;
//! - it adopts a guard already `WriteEnabled` by this operation, writing
//!   nothing;
//! - otherwise it moves `Held -> WriteEnabled` conditioned on the version
//!   it read before its last owner check, and reads it back.
//!
//! Takeover retires older owners' versions at the guard itself. The
//! generic guard semantics in `guard.rs` are not rewritten.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): empty until packet R implements
//! it.

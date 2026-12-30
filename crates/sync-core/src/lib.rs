//! `sync-core`: the pure merge logic of ThreeStrands replicated sync.
//!
//! [`state::ReplicaState`] is what devices actually replicate: each
//! device's whole replica as one mergeable state (see that module). The
//! operation graph below is the reference model it is checked against:
//! the same semantics stated as an explicit history of writes and the
//! writes each one replaced.
//!
//! This crate has no knowledge of envelopes, transports, or SQLite. It
//! implements a single idea: for one field on one entity, every applied
//! operation names its parents as the field's current frontier (the set of
//! operations not yet consumed by a known child). Applying an operation is
//! commutative, associative, and idempotent, so the same set of operations
//! converges to the same frontier no matter what order, how many times, or
//! with what gaps they arrive in.
//!
//! - A frontier of exactly one operation is conflict-free: that operation's
//!   value is the field's value.
//! - A frontier of more than one operation is a concurrent write. Pick the
//!   greatest `WinnerStamp` as the working value and keep every other
//!   frontier member around for conflict review via `FieldResolution`.
//! - Resolving a conflict is just an ordinary new operation whose `parents`
//!   is the entire current frontier, applied like any other operation.
//!
//! Entity existence is modeled as an ordinary field named
//! [`ENTITY_EXISTENCE_FIELD`], not as special casing in this crate: creation
//! writes `true`, deletion writes `false`, and a concurrent edit/delete race
//! is simply a frontier of more than one on that field like any other.

pub mod state;
pub use state::{Dot, FieldKey, ReplicaState, Resolution, StateError, StateValue};

pub use threestrands_sync_protocol::EntityType;

pub type DeviceId = [u8; 16];

/// The reserved field name recording whether an entity currently exists.
/// Creation writes `_entity = true` alongside every required field;
/// deletion writes `_entity = false`. Ordinary field edits never implicitly
/// resurrect a deleted entity — that is a property of how a caller chooses
/// to construct operations, not of this graph.
pub const ENTITY_EXISTENCE_FIELD: &str = "_entity";

#[cfg(any(test, feature = "test-support"))]
mod operation_graph;
#[cfg(any(test, feature = "test-support"))]
pub use operation_graph::{
    ApplyOutcome, EventId, FieldResolution, Operation, OperationGraph, OperationId, WinnerStamp,
};

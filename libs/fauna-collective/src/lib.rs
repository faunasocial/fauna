//! The collective — one peer component that measures, offers, plans and
//! shares work across a set of machines (`docs/goal/architecture/collective.md`).
//!
//! The core is a state machine with no input or output of its own: a host
//! calls [`node::Node::handle`] with an input and the time, and carries out
//! the outputs. Nothing in the core spawns a thread, opens a socket, reads a
//! clock, draws randomness or touches a file — the host hands each in — so one
//! crate serves a server, a phone and a browser tab, and every test is
//! deterministic. The one exception is `measure::os`, compiled for native
//! targets, which reads the operating system's own figures for the host's
//! probe.
//!
//! Built so far: the node's identity, the signed grow-only record and its
//! spread, the roster and admission rule, the offer's chain, the seal, the
//! term and its computed succession, the link with an in-process test link,
//! the measurer and the history. The task kinds, the plan and its checks, the
//! packer and settlement are later parts of the build (§ Implementation
//! status today).

pub mod bytes;
pub mod entry;
pub mod fixed;
pub mod history;
pub mod id;
pub mod link;
pub mod measure;
pub mod node;
pub mod offer;
pub mod record;
pub mod roster;
pub mod seal;
pub mod term;

pub use fauna_cbor::Cid;

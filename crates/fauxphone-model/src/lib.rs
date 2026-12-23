//! Plain types shared by the engine, the drivers and the reporters. This crate does no I/O.
//!
//! Everything here is serialisable, because a scenario, a capsule and a plugin message are all made of these types.

mod action;
mod capability;
mod event;
mod rule;
mod scenario;
mod time;
mod verdict;

pub use action::{Action, Key, Network, Step, Target};
pub use capability::{Capability, CapabilityReport, DriverInfo, Fidelity};
pub use event::{Event, EventMatch};
pub use rule::{Rule, RuleKind};
pub use scenario::{AppSpec, Fault, FaultStep, Futures, InputMode, Millis, Scenario, ServiceSpec, WorldSpec};
pub use time::Time;
pub use verdict::{RuleOutcome, RuleStatus, Verdict};

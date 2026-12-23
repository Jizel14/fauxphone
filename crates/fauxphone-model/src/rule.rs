use crate::EventMatch;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Something that must hold in every future.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// A sentence for the reader of the report.
    pub name: String,
    #[serde(flatten)]
    pub kind: RuleKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "rule", rename_all = "snake_case")]
pub enum RuleKind {
    /// Every event that matches `event` has these fields.
    Always { event: EventMatch, has: Map<String, Value> },
    /// `event` does not happen after `after`, until `until` happens (or until the end).
    NeverAfter {
        event: EventMatch,
        after: EventMatch,
        #[serde(default)]
        until: Option<EventMatch>,
        /// Tolerated delay, for something that was already on its way when `after` happened.
        #[serde(default)]
        grace_ms: u64,
    },
    /// Each time `after` happens, `event` follows within this time. Without `after`: counted from the start.
    EventuallyWithin {
        event: EventMatch,
        #[serde(default)]
        after: Option<EventMatch>,
        within_ms: u64,
    },
}

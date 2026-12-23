use crate::Time;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt;

/// One thing that happened in a world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// When the driver saw it, in world time.
    pub at: Time,
    /// Who said it: `app`, the name of a service, or `fauxphone` for the engine's own actions.
    pub source: String,
    /// What happened, for example `log`, `exited`, or a name chosen by the app.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
}

impl Event {
    /// The source of events written by the engine itself.
    pub const ENGINE: &'static str = "fauxphone";

    pub fn new(at: Time, source: impl Into<String>, kind: impl Into<String>) -> Self {
        Event { at, source: source.into(), kind: kind.into(), data: Map::new() }
    }

    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.data.insert(key.to_string(), value.into());
        self
    }

    /// The event without its time: what must be equal for two runs to have the same trace.
    pub fn signature(&self) -> String {
        let data = if self.data.is_empty() { String::new() } else { format!(" {}", Value::Object(self.data.clone())) };
        format!("{}/{}{data}", self.source, self.kind)
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:>10}  {}", self.at.to_string(), self.signature())
    }
}

/// Selects events. An absent field matches everything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub kind: String,
    /// Fields that must be present with exactly these values.
    #[serde(default, rename = "where", skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

impl EventMatch {
    pub fn matches(&self, event: &Event) -> bool {
        self.kind == event.kind
            && self.source.as_ref().is_none_or(|s| *s == event.source)
            && self.fields.iter().all(|(k, v)| event.data.get(k) == Some(v))
    }
}

impl fmt::Display for EventMatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.source.as_deref().unwrap_or("*"), self.kind)?;
        if !self.fields.is_empty() {
            write!(f, " {}", Value::Object(self.fields.clone()))?;
        }
        Ok(())
    }
}

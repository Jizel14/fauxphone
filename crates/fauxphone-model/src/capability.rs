use serde::{Deserialize, Serialize};
use std::fmt;

/// Something a driver may be able to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Start, stop and kill the app.
    Lifecycle,
    /// Taps, text and keys.
    Input,
    /// Pictures of the screen.
    Screen,
    /// The tree of visible elements.
    UiTree,
    /// Time that runs faster than real time.
    ClockSpeed,
    /// Moving the wall clock, as a user or a network time update does.
    ClockJump,
    /// Cutting, slowing or losing traffic.
    Network,
    /// Location and other sensors.
    Sensors,
    /// Battery level, power saving, deep sleep.
    Power,
    /// Granting and revoking permissions.
    Permissions,
    /// Saving a moment and returning to it without a replay.
    Moments,
    /// Servers started next to the app.
    Services,
    /// No way out to the internet or to other worlds.
    Isolation,
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = serde_json::to_value(self).ok();
        f.write_str(text.as_ref().and_then(|v| v.as_str()).unwrap_or("unknown"))
    }
}

/// How close a capability is to a real phone. The order matters: a report shows the lowest one a verdict used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fidelity {
    NotSimulated,
    Approximate,
    Real,
}

impl fmt::Display for Fidelity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Fidelity::NotSimulated => "not simulated",
            Fidelity::Approximate => "approximate",
            Fidelity::Real => "real",
        })
    }
}

/// What a driver declares for one capability, with a reason a user can read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityReport {
    pub capability: Capability,
    pub fidelity: Fidelity,
    pub reason: String,
}

/// Who a driver is and what it can honestly do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverInfo {
    pub name: String,
    pub version: String,
    /// A capability that is absent from this list counts as `not_simulated`.
    pub capabilities: Vec<CapabilityReport>,
}

impl DriverInfo {
    pub fn fidelity(&self, capability: Capability) -> Fidelity {
        self.capabilities.iter().find(|c| c.capability == capability).map_or(Fidelity::NotSimulated, |c| c.fidelity)
    }
}

use crate::{Capability, EventMatch};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Something the engine does to a world. A driver that cannot do one answers `DriverError::Unsupported`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    /// Start the app. Its data from a previous launch in the same world is kept.
    Launch,
    /// Ask the app to stop, as the system does when it closes an app.
    Stop,
    /// End the app at once, without a chance to save.
    Kill,
    /// `Kill` then `Launch`.
    Restart,
    Tap {
        target: Target,
    },
    Text {
        text: String,
    },
    Key {
        key: Key,
    },
    Network {
        state: Network,
    },
    /// Move the wall clock, forward or backward. Elapsed time (monotonic clocks, timers) does not move.
    ClockJump {
        by_ms: i64,
    },
    Location {
        latitude: f64,
        longitude: f64,
        #[serde(default)]
        accuracy_m: Option<f64>,
    },
    Battery {
        percent: u8,
        charging: bool,
    },
    /// Put the device in deep sleep, or wake it.
    Sleep {
        on: bool,
    },
    Permission {
        name: String,
        granted: bool,
    },
    /// Send one line to the standard input of a service, for example to make it slow.
    Service {
        name: String,
        line: String,
    },
    ServiceStop {
        name: String,
    },
    ServiceStart {
        name: String,
    },
    /// Done by the engine: wait until the app or a service has said something since the last action. The times of the
    /// next steps, of the moment and of the end then count from there. A fast clock makes the start of an app look long
    /// and irregular; waiting for it is what makes the rest repeatable. Too late is `could_not_check`, not a failure: use
    /// a rule for a limit.
    WaitFor {
        event: EventMatch,
        timeout_ms: u64,
    },
    /// Write a named event in the timeline and do nothing else.
    Mark {
        name: String,
    },
}

impl Action {
    /// What a driver needs for this action, or `None` when the engine does it alone.
    pub fn needs(&self) -> Option<Capability> {
        Some(match self {
            Action::Launch | Action::Stop | Action::Kill | Action::Restart => Capability::Lifecycle,
            Action::Tap { .. } | Action::Text { .. } | Action::Key { .. } => Capability::Input,
            Action::Network { .. } => Capability::Network,
            Action::ClockJump { .. } => Capability::ClockJump,
            Action::Location { .. } => Capability::Sensors,
            Action::Battery { .. } | Action::Sleep { .. } => Capability::Power,
            Action::Permission { .. } => Capability::Permissions,
            Action::Service { .. } | Action::ServiceStop { .. } | Action::ServiceStart { .. } => Capability::Services,
            Action::Mark { .. } | Action::WaitFor { .. } => return None,
        })
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&serde_json::to_string(self).map_err(|_| fmt::Error)?)
    }
}

/// What to tap. `Id` is a stable name given by the app (test key, resource id); `Text` is what the user reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Id(String),
    Text(String),
    /// Pixels from the top left corner.
    Point(i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Back,
    Home,
    Enter,
}

/// The state of the device's network, until the next change. Delays are in world time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    /// Normal traffic, no fault.
    Online,
    /// No network interface: a connection fails at once, as in airplane mode.
    Offline,
    /// The network looks connected but every packet is lost.
    Blackhole,
    /// A bad network.
    Degraded {
        /// Added to each packet, in each direction.
        delay_ms: u32,
        #[serde(default)]
        jitter_ms: u32,
        #[serde(default)]
        loss_percent: f32,
    },
}

/// An action at a moment of a sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// World time in milliseconds, from the start of the sequence this step is in. Steps are absolute, not relative
    /// to the previous one, so that removing one step while shrinking does not move the others. See also
    /// [`Action::WaitFor`].
    pub at_ms: u64,
    #[serde(flatten)]
    pub action: Action,
}

//! What a driver implements.
//!
//! A [`DeviceDriver`] opens a [`Session`]: one device, its services and its private network, with one clock. The engine
//! calls [`Session::advance_to`] to let time pass, does actions, and reads events.
//!
//! What every driver has is a method of `Session`. What only some have is a separate trait, reached by an accessor that
//! returns `None` by default. The accessors and [`DriverInfo`] must agree: a capability that is declared
//! `not_simulated` has no accessor, and the other way round.
//!
//! All calls block, and the engine calls one session from one thread. Two sessions may run at the same time.

use fauxphone_model::{Action, Capability, DriverInfo, Event, Key, Network, Target, Time, WorldSpec};
use std::fmt;

pub type Result<T> = std::result::Result<T, DriverError>;

/// Why a driver could not do something. None of these is ever a failure of the app: the verdict is `could_not_check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    /// This driver cannot do it at all.
    Unsupported(Capability),
    /// Not now: not enough memory, a missing tool. The sentence says what to do.
    Refused(String),
    /// It should have worked.
    Broken(String),
}

impl fmt::Display for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriverError::Unsupported(c) => write!(f, "this driver does not support {c}"),
            DriverError::Refused(m) | DriverError::Broken(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for DriverError {}

impl From<std::io::Error> for DriverError {
    fn from(e: std::io::Error) -> Self {
        DriverError::Broken(e.to_string())
    }
}

/// One line of `fauxphone doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    /// `Err` holds a sentence that says what is missing and what to do.
    pub result: std::result::Result<String, String>,
    /// The driver cannot work without it.
    pub required: bool,
}

/// Opens worlds. Shared between threads.
pub trait DeviceDriver: Send + Sync {
    /// What this driver can do on this machine, for this world: a missing optional tool lowers a fidelity here.
    fn info(&self, spec: &WorldSpec) -> DriverInfo;

    /// Looks at the machine and changes nothing.
    fn doctor(&self) -> Vec<Check>;

    /// Opens a world: device ready, services ready, app installed but not launched. Must check free memory and disk
    /// first and answer `Refused` rather than slow the computer down.
    fn open(&self, spec: &WorldSpec) -> Result<Box<dyn Session>>;
}

/// An open world. Dropping it must stop everything it started, and nothing else.
pub trait Session: Send {
    /// World time. Never goes back.
    fn now(&self) -> Time;

    /// Lets the world run until this time. Returns at once when it is already past.
    fn advance_to(&mut self, time: Time) -> Result<()>;

    /// Events seen since the last call, oldest first. Two kinds are fixed: `log` (field `line`), a line of free text,
    /// and `exited` (fields `expected`: the engine asked for it, `ok`: no error, and `code` or `signal`). An app that
    /// ends by itself is an event, not an error of the driver.
    fn events(&mut self) -> Result<Vec<Event>>;

    fn launch(&mut self) -> Result<()>;

    /// Asks the app to stop, and waits for it for a short time.
    fn stop(&mut self) -> Result<()>;

    fn kill(&mut self) -> Result<()>;

    fn tap(&mut self, _target: &Target) -> Result<()> {
        Err(DriverError::Unsupported(Capability::Input))
    }

    fn text(&mut self, _text: &str) -> Result<()> {
        Err(DriverError::Unsupported(Capability::Input))
    }

    fn key(&mut self, _key: Key) -> Result<()> {
        Err(DriverError::Unsupported(Capability::Input))
    }

    /// A PNG picture of the screen.
    fn screenshot(&mut self) -> Result<Vec<u8>> {
        Err(DriverError::Unsupported(Capability::Screen))
    }

    fn ui_tree(&mut self) -> Result<UiNode> {
        Err(DriverError::Unsupported(Capability::UiTree))
    }

    fn usage(&mut self) -> Result<Usage>;

    fn moments(&mut self) -> Option<&mut dyn MomentStore> {
        None
    }

    fn clock(&mut self) -> Option<&mut dyn ClockControl> {
        None
    }

    fn network(&mut self) -> Option<&mut dyn NetworkControl> {
        None
    }

    fn sensors(&mut self) -> Option<&mut dyn SensorControl> {
        None
    }

    fn power(&mut self) -> Option<&mut dyn PowerControl> {
        None
    }

    fn permissions(&mut self) -> Option<&mut dyn PermissionControl> {
        None
    }

    fn services(&mut self) -> Option<&mut dyn ServiceControl> {
        None
    }
}

/// Saves and returns to a point of a world. Without it, the engine replays from the start.
pub trait MomentStore {
    /// Saves everything under this name: memory, disk, clock, services.
    fn save(&mut self, name: &str) -> Result<()>;

    /// Puts the session back at the moment. World time also goes back to the time of the save: the only case where
    /// [`Session::now`] may decrease. Events that were not read yet are dropped.
    fn branch(&mut self, name: &str) -> Result<()>;

    fn drop_moment(&mut self, name: &str) -> Result<()>;
}

pub trait ClockControl {
    /// Moves the wall clock only. Timers and elapsed time are not affected.
    fn jump(&mut self, by_ms: i64) -> Result<()>;
}

pub trait NetworkControl {
    fn set(&mut self, state: &Network) -> Result<()>;
}

pub trait SensorControl {
    fn location(&mut self, latitude: f64, longitude: f64, accuracy_m: Option<f64>) -> Result<()>;
}

pub trait PowerControl {
    fn battery(&mut self, percent: u8, charging: bool) -> Result<()>;
    fn sleep(&mut self, on: bool) -> Result<()>;
}

pub trait PermissionControl {
    fn set(&mut self, name: &str, granted: bool) -> Result<()>;
}

/// The servers of the world. They are started by [`DeviceDriver::open`].
pub trait ServiceControl {
    fn start(&mut self, name: &str) -> Result<()>;
    fn stop(&mut self, name: &str) -> Result<()>;
    /// Writes one line on the standard input of the service.
    fn send(&mut self, name: &str, line: &str) -> Result<()>;
}

/// A visible element. Bounds are pixels: left, top, right, bottom.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiNode {
    pub id: Option<String>,
    pub text: Option<String>,
    pub bounds: [i32; 4],
    pub children: Vec<UiNode>,
}

impl UiNode {
    /// The middle of the first element that matches, depth first.
    pub fn find(&self, target: &Target) -> Option<(i32, i32)> {
        let hit = match target {
            Target::Point(x, y) => return Some((*x, *y)),
            Target::Id(id) => self.id.as_ref() == Some(id),
            Target::Text(text) => self.text.as_ref() == Some(text),
        };
        if hit {
            let [l, t, r, b] = self.bounds;
            return Some(((l + r) / 2, (t + b) / 2));
        }
        self.children.iter().find_map(|c| c.find(target))
    }
}

/// What a world costs now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub memory_bytes: u64,
    pub disk_bytes: u64,
}

/// Does one action on a session, through the right trait.
pub fn perform(session: &mut dyn Session, action: &Action) -> Result<()> {
    fn need<T>(control: Option<T>, capability: Capability) -> Result<T> {
        control.ok_or(DriverError::Unsupported(capability))
    }
    match action {
        Action::Launch => session.launch(),
        Action::Stop => session.stop(),
        Action::Kill => session.kill(),
        Action::Restart => {
            session.kill()?;
            session.launch()
        }
        Action::Tap { target } => session.tap(target),
        Action::Text { text } => session.text(text),
        Action::Key { key } => session.key(*key),
        Action::Network { state } => need(session.network(), Capability::Network)?.set(state),
        Action::ClockJump { by_ms } => need(session.clock(), Capability::ClockJump)?.jump(*by_ms),
        Action::Location { latitude, longitude, accuracy_m } => {
            need(session.sensors(), Capability::Sensors)?.location(*latitude, *longitude, *accuracy_m)
        }
        Action::Battery { percent, charging } => need(session.power(), Capability::Power)?.battery(*percent, *charging),
        Action::Sleep { on } => need(session.power(), Capability::Power)?.sleep(*on),
        Action::Permission { name, granted } => {
            need(session.permissions(), Capability::Permissions)?.set(name, *granted)
        }
        Action::Service { name, line } => need(session.services(), Capability::Services)?.send(name, line),
        Action::ServiceStop { name } => need(session.services(), Capability::Services)?.stop(name),
        Action::ServiceStart { name } => need(session.services(), Capability::Services)?.start(name),
        // The engine does these.
        Action::Mark { .. } | Action::WaitFor { .. } => Ok(()),
    }
}

use crate::{Action, Capability, Fidelity, Rule, Step};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The app under test, as the driver must start it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSpec {
    /// Program and arguments (Linux), or the path of the package to install (Android).
    pub command: Vec<String>,
    /// Name of the package or main activity, for drivers that need one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub input: InputMode,
    /// Other files that make this build what it is, for example the library that holds the code of a Flutter app. A
    /// capsule keeps their fingerprints next to the ones of the files in `command`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
}

/// How taps reach the app on a driver that has several ways.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    /// The normal input of the driver.
    #[default]
    Native,
    /// One JSON line per action on standard input, for a program without a window.
    Stdin,
}

/// A server the app needs, started in the world before the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceSpec {
    pub name: String,
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The service is ready when this TCP port accepts a connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_port: Option<u16>,
}

/// All a driver needs to open a world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldSpec {
    pub app: AppSpec,
    pub services: Vec<ServiceSpec>,
    /// World seconds per real second. A driver that cannot speed time up runs at 1 and says so in its capabilities.
    pub speed: u32,
    /// Wall clock when the world starts, in seconds since 1970. `None`: the clock of the host.
    pub start_wall_s: Option<i64>,
    /// Seed for anything random the driver does itself, such as packet loss.
    pub seed: u64,
    /// An empty folder that belongs to this world. The engine deletes it at the end.
    pub dir: PathBuf,
    /// Memory limit of the whole world.
    pub memory_mb: u64,
}

/// A number of milliseconds: fixed, or drawn between two values for each future.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Millis {
    Fixed(u64),
    Between(u64, u64),
}

/// One step of a fault, relative to the previous step of the same fault.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaultStep {
    pub after_ms: Millis,
    #[serde(flatten)]
    pub action: Action,
}

/// Something that may go wrong in a future: a cut then a return of the network, a restart, a double tap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub name: String,
    pub steps: Vec<FaultStep>,
}

/// How futures are drawn from the moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Futures {
    pub count: u32,
    /// The first future has no fault, the next ones have one fault each, the others up to this number.
    pub max_faults: u32,
    #[serde(default, rename = "fault")]
    pub faults: Vec<Fault>,
}

/// A test: a way to a moment, what follows it, what may go wrong, and what must hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    #[serde(default)]
    pub seed: u64,
    #[serde(default = "one")]
    pub speed: u32,
    #[serde(default)]
    pub start_wall_s: Option<i64>,
    /// From the start of the world to the moment. The app is launched by a step like any other.
    pub before: Vec<Step>,
    /// World time of the moment, from the start.
    pub moment_ms: u64,
    /// Common to every future, times from the moment.
    pub after: Vec<Step>,
    /// End of a future, from the moment.
    pub end_ms: u64,
    #[serde(default)]
    pub futures: Option<Futures>,
    #[serde(default, rename = "rule")]
    pub rules: Vec<Rule>,
    /// Refuse to give a verdict when one of these is less faithful than asked.
    #[serde(default)]
    pub require: BTreeMap<Capability, Fidelity>,
}

fn one() -> u32 {
    1
}

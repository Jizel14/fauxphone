//! `fauxphone.toml`: how to start the app and its servers. It lives in the repository of the app, not in this one.

use fauxphone_model::{AppSpec, InputMode, Scenario, ServiceSpec};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE: &str = "fauxphone.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    #[serde(default = "linux")]
    pub driver: String,
    /// Limit for one world.
    #[serde(default = "memory")]
    pub memory_mb: u64,
    /// Names of variables of the environment that the app and the servers need and that nobody may read in a report.
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub input: InputMode,
    /// Builds of the app by name. The first one that is not `bad` is used when none is asked for.
    #[serde(rename = "build")]
    pub builds: Vec<Build>,
    #[serde(default, rename = "service")]
    pub services: Vec<ServiceSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub name: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub package: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Files other than the ones in `command` whose change means another build.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// A build with a known bug: `prove` expects the scenario to be red on it.
    #[serde(default)]
    pub bad: bool,
}

fn linux() -> String {
    "linux".into()
}

fn memory() -> u64 {
    1000
}

impl Project {
    /// Looks for the file in this folder, then in the ones above.
    pub fn find(from: &Path) -> Result<PathBuf, String> {
        let from = from.canonicalize().map_err(|e| format!("{}: {e}", from.display()))?;
        let found = from.ancestors().map(|d| d.join(FILE)).find(|f| f.is_file());
        found.ok_or_else(|| format!("no {FILE} in {} or above", from.display()))
    }

    pub fn read(file: &Path) -> Result<Project, String> {
        let p: Project = read_toml(file)?;
        if p.builds.is_empty() {
            return Err(format!("{}: no [[build]]", file.display()));
        }
        Ok(p)
    }

    pub fn build(&self, name: Option<&str>) -> Result<&Build, String> {
        let names = || self.builds.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ");
        match name {
            Some(n) => self
                .builds
                .iter()
                .find(|b| b.name == n)
                .ok_or(format!("no build is called {n}; there are: {}", names())),
            None => {
                self.builds.iter().find(|b| !b.bad).ok_or("every build is marked bad: choose one with --build".into())
            }
        }
    }

    pub fn app(&self, build: &Build) -> AppSpec {
        AppSpec {
            command: build.command.clone(),
            package: build.package.clone(),
            env: build.env.clone(),
            input: self.input,
            files: build.files.clone(),
        }
    }

    /// The secrets that have a value now, by name.
    pub fn secrets(&self) -> Result<BTreeMap<String, String>, String> {
        let value =
            |n: &String| std::env::var(n).map(|v| (n.clone(), v)).map_err(|_| format!("the secret {n} is not set"));
        self.secrets.iter().map(value).collect()
    }
}

pub fn read_scenario(file: &Path) -> Result<Scenario, String> {
    let s: Scenario = read_toml(file)?;
    for steps in [&s.before, &s.after] {
        if !steps.is_sorted_by_key(|s| s.at_ms) {
            return Err(format!("{}: the steps are not in the order of at_ms", file.display()));
        }
    }
    if s.before.last().is_some_and(|l| l.at_ms > s.moment_ms) {
        return Err(format!("{}: a step of `before` comes after moment_ms", file.display()));
    }
    Ok(s)
}

fn read_toml<T: serde::de::DeserializeOwned>(file: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

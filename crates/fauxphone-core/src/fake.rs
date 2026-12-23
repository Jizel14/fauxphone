//! A driver without a device, for the tests of the engine. Its app sends a position every second and must be silent
//! after a tap on `stop`. With the bug, a position that could not be sent goes out when the network is back.

use crate::driver::*;
use fauxphone_model::*;

#[derive(Default)]
pub struct Fake {
    pub bug: bool,
    pub snapshots: bool,
    pub refuses: bool,
    pub late: Time,
}

#[derive(Clone, Default)]
struct State {
    now: Time,
    running: bool,
    stopped: bool,
    cut: bool,
    waiting: bool,
    events: Vec<Event>,
}

struct FakeSession {
    bug: bool,
    snapshots: bool,
    late: Time,
    state: State,
    saved: Option<State>,
}

impl DeviceDriver for Fake {
    fn info(&self, _: &WorldSpec) -> DriverInfo {
        let report =
            |capability, fidelity| CapabilityReport { capability, fidelity, reason: "a fake device for tests".into() };
        let capabilities = vec![
            report(Capability::Lifecycle, Fidelity::Real),
            report(Capability::Input, Fidelity::Real),
            report(Capability::Network, Fidelity::Approximate),
            report(Capability::ClockJump, Fidelity::Real),
        ];
        DriverInfo { name: "fake".into(), version: "0".into(), capabilities }
    }

    fn doctor(&self) -> Vec<Check> {
        vec![]
    }

    fn open(&self, _: &WorldSpec) -> Result<Box<dyn Session>> {
        if self.refuses {
            return Err(DriverError::Refused("not enough memory".into()));
        }
        let Fake { bug, snapshots, late, .. } = *self;
        Ok(Box::new(FakeSession { bug, snapshots, late, state: State::default(), saved: None }))
    }
}

impl FakeSession {
    fn say(&mut self, kind: &str) {
        self.state.events.push(Event::new(self.state.now, "app", kind));
    }
}

impl Session for FakeSession {
    fn now(&self) -> Time {
        self.state.now
    }

    fn advance_to(&mut self, time: Time) -> Result<()> {
        while self.state.now < time {
            let next = Time((self.state.now.0 / 1_000_000 + 1) * 1_000_000);
            self.state.now = next.min(time);
            if self.state.now == next && self.state.running && !self.state.stopped {
                if self.state.cut { self.state.waiting = true } else { self.say("sent") }
            }
        }
        self.state.now = self.state.now + self.late;
        Ok(())
    }

    fn events(&mut self) -> Result<Vec<Event>> {
        Ok(std::mem::take(&mut self.state.events))
    }

    fn launch(&mut self) -> Result<()> {
        self.state.running = true;
        self.say("started");
        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.kill()
    }

    fn kill(&mut self) -> Result<()> {
        self.state.running = false;
        Ok(())
    }

    fn tap(&mut self, _: &Target) -> Result<()> {
        self.state.stopped = true;
        self.say("stopped");
        Ok(())
    }

    fn usage(&mut self) -> Result<Usage> {
        Ok(Usage::default())
    }

    fn moments(&mut self) -> Option<&mut dyn MomentStore> {
        if self.snapshots { Some(self) } else { None }
    }

    fn network(&mut self) -> Option<&mut dyn NetworkControl> {
        Some(self)
    }

    fn clock(&mut self) -> Option<&mut dyn ClockControl> {
        Some(self)
    }
}

impl MomentStore for FakeSession {
    fn save(&mut self, _: &str) -> Result<()> {
        self.saved = Some(self.state.clone());
        Ok(())
    }

    fn branch(&mut self, _: &str) -> Result<()> {
        self.state = self.saved.clone().ok_or(DriverError::Broken("no moment".into()))?;
        Ok(())
    }

    fn drop_moment(&mut self, _: &str) -> Result<()> {
        self.saved = None;
        Ok(())
    }
}

impl NetworkControl for FakeSession {
    fn set(&mut self, state: &Network) -> Result<()> {
        self.state.cut = *state != Network::Online;
        if !self.state.cut && std::mem::take(&mut self.state.waiting) && (self.bug || !self.state.stopped) {
            self.say("sent");
        }
        Ok(())
    }
}

impl ClockControl for FakeSession {
    fn jump(&mut self, _: i64) -> Result<()> {
        Ok(())
    }
}

/// Stop at 5 s after the moment; the network may be cut before and come back after.
pub fn scenario() -> Scenario {
    let value = serde_json::json!({
        "name": "stop means stop", "seed": 7, "moment_ms": 3000, "end_ms": 30000,
        "before": [{"at_ms": 0, "do": "launch"}],
        "after": [{"at_ms": 5000, "do": "tap", "target": {"id": "stop"}}],
        "futures": {"count": 12, "max_faults": 2, "fault": [
            {"name": "cut", "steps": [
                {"after_ms": [0, 3000], "do": "network", "state": "offline"},
                {"after_ms": [6000, 9000], "do": "network", "state": "online"}]},
            {"name": "jump", "steps": [{"after_ms": [0, 20000], "do": "clock_jump", "by_ms": 3600000}]}
        ]},
        "rule": [{"name": "silent after stop", "rule": "never_after",
                  "event": {"kind": "sent"}, "after": {"kind": "stopped"}}]
    });
    serde_json::from_value(value).expect("the test scenario is valid")
}

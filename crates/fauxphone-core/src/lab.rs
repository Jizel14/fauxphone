//! Runs futures in worlds and says what is known about them.

use crate::driver::{DeviceDriver, DriverError, Session, Usage, perform};
use crate::futures::Plan;
use crate::redact::Redactor;
use crate::rules;
use fauxphone_model::{
    Action, AppSpec, Capability, DriverInfo, Event, Fidelity, RuleOutcome, RuleStatus, Scenario, ServiceSpec, Step,
    Time, Verdict, WorldSpec,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MOMENT: &str = "moment";

/// When the host is so late that a step runs this long after its time, the timeline is not the one that was asked for.
pub const MAX_LATE: Time = Time::from_millis(2_000);

/// What is the same for all the futures of a scenario.
pub struct Lab<'a> {
    pub driver: &'a dyn DeviceDriver,
    pub app: &'a AppSpec,
    pub services: &'a [ServiceSpec],
    pub scenario: &'a Scenario,
    /// Folder for the worlds. Each world gets its own folder in it, deleted at the end.
    pub work_dir: PathBuf,
    pub memory_mb: u64,
    pub redactor: Redactor,
    /// Worlds at the same time.
    pub jobs: usize,
}

/// One future that was run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunResult {
    pub plan: Plan,
    pub verdict: Verdict,
    pub outcomes: Vec<RuleOutcome>,
    /// Why the verdict is `could_not_check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doubt: Option<String>,
    pub events: Vec<Event>,
    pub cost: Cost,
}

/// Real costs, for the report and the measurements.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Cost {
    /// Open the world and reach the moment, or return to a saved one.
    pub to_moment: Duration,
    /// True when the moment was reached by a replay from the start.
    pub replayed: bool,
    /// From the moment to the end.
    pub future: Duration,
    pub memory_bytes: u64,
    pub disk_bytes: u64,
    /// The latest step, in world time.
    pub late: Time,
}

impl RunResult {
    pub fn broken_rule(&self) -> Option<(&str, &str)> {
        self.outcomes.iter().find_map(|o| match &o.status {
            RuleStatus::Broken { message, .. } => Some((o.rule.as_str(), message.as_str())),
            _ => None,
        })
    }

    pub fn trace(&self) -> Vec<String> {
        trace(&self.events)
    }
}

/// The order of the events without their times. `log` lines are left out: they are free text, often with a date in it.
pub fn trace(events: &[Event]) -> Vec<String> {
    events.iter().filter(|e| e.kind != "log").map(Event::signature).collect()
}

/// The trace of each source alone. Two sources are read from two pipes, so their exact interleaving means less than the
/// order inside one source.
pub fn trace_by_source(events: &[Event]) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in events.iter().filter(|e| e.kind != "log") {
        map.entry(e.source.clone()).or_default().push(e.signature());
    }
    map
}

/// All the futures of a scenario.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioResult {
    pub scenario: String,
    pub verdict: Verdict,
    pub driver: DriverInfo,
    /// The least faithful capability that the scenario used.
    pub lowest_fidelity: Option<(Capability, Fidelity, String)>,
    /// Rules that no future exercised. Their presence turns a pass into `could_not_check`.
    pub never_exercised: Vec<String>,
    pub runs: Vec<RunResult>,
}

impl Lab<'_> {
    /// Runs all the plans and joins their verdicts.
    pub fn run(&self, plans: &[Plan], on_done: &(dyn Fn(&RunResult) + Sync)) -> ScenarioResult {
        let spec = self.spec(self.scenario.seed, PathBuf::new());
        let driver = self.driver.info(&spec);
        let used = self.capabilities(plans);
        let lowest = used
            .iter()
            .map(|&c| {
                let reason = driver.capabilities.iter().find(|r| r.capability == c).map(|r| r.reason.clone());
                (c, driver.fidelity(c), reason.unwrap_or_else(|| "not declared by the driver".into()))
            })
            .min_by_key(|(_, f, _)| *f);

        let refusal = self.refusal(&driver);
        let runs = match refusal {
            Some(why) => plans.iter().map(|p| doubtful(p.clone(), vec![], Cost::default(), why.clone())).collect(),
            None => self.run_all(plans, on_done),
        };

        let exercised: BTreeSet<&str> = runs
            .iter()
            .flat_map(|r| &r.outcomes)
            .filter(|o| o.status != RuleStatus::NotExercised)
            .map(|o| o.rule.as_str())
            .collect();
        let never_exercised: Vec<String> =
            self.scenario.rules.iter().map(|r| r.name.clone()).filter(|n| !exercised.contains(n.as_str())).collect();
        let mut verdict = Verdict::all(runs.iter().map(|r| r.verdict));
        if verdict == Verdict::Pass && !never_exercised.is_empty() {
            verdict = Verdict::CouldNotCheck;
        }
        let scenario = self.scenario.name.clone();
        ScenarioResult { scenario, verdict, driver, lowest_fidelity: lowest, never_exercised, runs }
    }

    /// Runs one plan in a new world.
    pub fn run_one(&self, plan: &Plan) -> RunResult {
        self.run(std::slice::from_ref(plan), &|_| {}).runs.remove(0)
    }

    fn capabilities(&self, plans: &[Plan]) -> BTreeSet<Capability> {
        let steps = self.scenario.before.iter().chain(plans.iter().flat_map(|p| &p.steps));
        let mut used: BTreeSet<_> = steps.filter_map(|s| s.action.needs()).collect();
        if self.scenario.speed > 1 {
            used.insert(Capability::ClockSpeed);
        }
        if !self.services.is_empty() {
            used.insert(Capability::Services);
        }
        used
    }

    fn refusal(&self, driver: &DriverInfo) -> Option<String> {
        if self.scenario.rules.is_empty() {
            return Some("the scenario has no rule, so there is nothing to check".into());
        }
        if self.scenario.speed == 0 {
            return Some("the speed is 0".into());
        }
        self.scenario.require.iter().find(|(c, min)| driver.fidelity(**c) < **min).map(|(c, min)| {
            format!(
                "the scenario requires {c} to be {min}, and the driver {} gives {}",
                driver.name,
                driver.fidelity(*c)
            )
        })
    }

    fn spec(&self, seed: u64, dir: PathBuf) -> WorldSpec {
        WorldSpec {
            app: self.app.clone(),
            services: self.services.to_vec(),
            speed: self.scenario.speed,
            start_wall_s: self.scenario.start_wall_s,
            seed,
            dir,
            memory_mb: self.memory_mb,
        }
    }

    fn run_all(&self, plans: &[Plan], on_done: &(dyn Fn(&RunResult) + Sync)) -> Vec<RunResult> {
        let next = AtomicUsize::new(0);
        let done = Mutex::new(HashMap::new());
        std::thread::scope(|scope| {
            for _ in 0..self.jobs.clamp(1, plans.len().max(1)) {
                scope.spawn(|| {
                    // A session with a saved moment is used again for the next future. The others are used once.
                    let mut saved: Option<World> = None;
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(plan) = plans.get(i) else { break };
                        let result = self.run_plan(plan, &mut saved);
                        on_done(&result);
                        done.lock().unwrap().insert(i, result);
                    }
                });
            }
        });
        let mut done = done.into_inner().unwrap();
        (0..plans.len()).filter_map(|i| done.remove(&i)).collect()
    }

    fn run_plan(&self, plan: &Plan, saved: &mut Option<World>) -> RunResult {
        let mut events = vec![];
        let mut cost = Cost::default();
        let error = self.try_plan(plan, saved, &mut events, &mut cost).err();
        if error.is_some() {
            *saved = None;
        }
        self.judge(plan.clone(), events, cost, error)
    }

    fn try_plan(
        &self,
        plan: &Plan,
        saved: &mut Option<World>,
        events: &mut Vec<Event>,
        cost: &mut Cost,
    ) -> Result<(), DriverError> {
        let start = Instant::now();
        let mut world = match saved.take() {
            Some(mut world) => {
                let moments = world.session.moments();
                moments.ok_or(DriverError::Unsupported(Capability::Moments))?.branch(MOMENT)?;
                events.clone_from(&world.before);
                world
            }
            None => {
                cost.replayed = true;
                let mut world = self.open(plan.seed)?;
                let origin = self.play(&mut *world.session, Time::ZERO, &self.scenario.before, events, cost)?;
                let moment = origin + Time::from_millis(self.scenario.moment_ms);
                self.settle(&mut *world.session, moment, events, cost)?;
                if let Some(m) = world.session.moments() {
                    m.save(MOMENT)?;
                    world.before.clone_from(events);
                    world.can_branch = true;
                }
                world
            }
        };
        cost.to_moment = start.elapsed();

        let start = Instant::now();
        let session = &mut *world.session;
        let moment = session.now();
        events.push(Event::new(moment, Event::ENGINE, "moment"));
        let origin = self.play(session, moment, &plan.steps, events, cost)?;
        self.settle(session, origin + Time::from_millis(self.scenario.end_ms), events, cost)?;
        events.push(Event::new(session.now(), Event::ENGINE, "end"));
        let Usage { memory_bytes, disk_bytes } = session.usage()?;
        (cost.memory_bytes, cost.disk_bytes) = (memory_bytes, disk_bytes);
        cost.future = start.elapsed();
        if world.can_branch {
            *saved = Some(world);
        }
        Ok(())
    }

    fn open(&self, seed: u64) -> Result<World, DriverError> {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = WorldDir(self.work_dir.join(format!("world-{}-{n}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let session = self.driver.open(&self.spec(seed, dir.0.clone()))?;
        Ok(World { session, before: vec![], can_branch: false, _dir: dir })
    }

    /// Does the steps at their times from `origin`, and returns the origin, which a `WaitFor` moves.
    fn play(
        &self,
        session: &mut dyn Session,
        mut origin: Time,
        steps: &[Step],
        events: &mut Vec<Event>,
        cost: &mut Cost,
    ) -> Result<Time, DriverError> {
        // Events that a wait may use: the ones since the last action. What an action causes may be read before the wait
        // that follows it begins.
        let mut from = events.len();
        for step in steps {
            let due = origin + Time::from_millis(step.at_ms);
            self.settle(session, due, events, cost)?;
            if !matches!(step.action, Action::WaitFor { .. }) {
                from = events.len();
            }
            events.push(action_event(session.now(), &step.action));
            perform(session, &step.action)?;
            if let Action::WaitFor { event, timeout_ms } = &step.action {
                let limit = session.now() + Time::from_millis(*timeout_ms);
                let mut unread = from;
                let at = loop {
                    if let Some(e) = events[unread..].iter().find(|e| event.matches(e)) {
                        break e.at;
                    }
                    if session.now() > limit {
                        return Err(DriverError::Refused(format!(
                            "{event} did not come in {timeout_ms} ms of world time"
                        )));
                    }
                    unread = events.len();
                    // Short, so that the next step is not late: it counts from the time of the event.
                    session.advance_to(session.now() + Time::from_millis(20))?;
                    events.extend(session.events()?);
                };
                origin = at.max(due) - Time::from_millis(step.at_ms);
            }
        }
        Ok(origin)
    }

    /// Lets time pass and reads what happened.
    fn settle(
        &self,
        session: &mut dyn Session,
        until: Time,
        events: &mut Vec<Event>,
        cost: &mut Cost,
    ) -> Result<(), DriverError> {
        let due = until.max(session.now());
        session.advance_to(until)?;
        cost.late = cost.late.max(session.now() - due);
        events.extend(session.events()?);
        Ok(())
    }

    fn judge(&self, plan: Plan, mut events: Vec<Event>, cost: Cost, error: Option<DriverError>) -> RunResult {
        events.sort_by_key(|e| e.at);
        for e in &mut events {
            self.redactor.event(e);
        }
        if let Some(e) = error {
            return doubtful(plan, events, cost, self.redactor.text(&e.to_string()));
        }
        if !events.iter().any(|e| e.source == "app" && e.kind != "exited") {
            let output = events.iter().rev().find(|e| e.kind == "exited").map(|e| format!(" ({})", e.signature()));
            return doubtful(plan, events, cost, format!("the app said nothing{}", output.unwrap_or_default()));
        }
        if cost.late > MAX_LATE {
            let why = format!("this computer was too slow: a step ran {} of world time late", cost.late);
            return doubtful(plan, events, cost, why);
        }
        let end = events.last().map_or(Time::ZERO, |e| e.at);
        let mut outcomes = rules::check(&self.scenario.rules, &events, end);
        outcomes.extend(rules::crash(&events));
        let broken = outcomes.iter().any(|o| matches!(o.status, RuleStatus::Broken { .. }));
        let held = outcomes.iter().any(|o| o.status == RuleStatus::Held);
        let (verdict, doubt) = match (broken, held) {
            (true, _) => (Verdict::Fail, None),
            (false, true) => (Verdict::Pass, None),
            _ => (Verdict::CouldNotCheck, Some("no rule was exercised in this future".to_string())),
        };
        RunResult { plan, verdict, outcomes, doubt, events, cost }
    }
}

fn action_event(at: Time, action: &Action) -> Event {
    let mut data = match serde_json::to_value(action) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => Default::default(),
    };
    let kind = data.remove("do").and_then(|k| k.as_str().map(String::from)).unwrap_or_default();
    Event { at, source: Event::ENGINE.into(), kind, data }
}

fn doubtful(plan: Plan, events: Vec<Event>, cost: Cost, why: String) -> RunResult {
    RunResult { plan, verdict: Verdict::CouldNotCheck, outcomes: vec![], doubt: Some(why), events, cost }
}

/// The session is declared first, so it is closed before its folder is deleted.
struct World {
    session: Box<dyn Session>,
    before: Vec<Event>,
    can_branch: bool,
    _dir: WorldDir,
}

struct WorldDir(PathBuf);

impl Drop for WorldDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, scenario};
    use crate::futures::plan;

    fn lab<'a>(driver: &'a Fake, app: &'a AppSpec, scenario: &'a Scenario) -> Lab<'a> {
        let work_dir = std::env::temp_dir().join("fauxphone-core-tests");
        Lab { driver, app, services: &[], scenario, work_dir, memory_mb: 1, redactor: Redactor::default(), jobs: 3 }
    }

    #[test]
    fn finds_the_bug_only_in_the_bad_build_with_and_without_snapshots() {
        let (app, s) = (AppSpec::default(), scenario());
        for snapshots in [false, true] {
            let good = Fake { snapshots, ..Fake::default() };
            let result = lab(&good, &app, &s).run(&plan(&s), &|_| {});
            assert_eq!(result.verdict, Verdict::Pass, "{result:#?}");
            assert_eq!(result.runs.len(), 12);
            assert_eq!(result.runs.iter().any(|r| !r.cost.replayed), snapshots);

            let bad = Fake { bug: true, snapshots, ..Fake::default() };
            let result = lab(&bad, &app, &s).run(&plan(&s), &|_| {});
            assert_eq!(result.verdict, Verdict::Fail);
            assert_eq!(result.runs[0].verdict, Verdict::Pass);
            assert_eq!(result.runs[1].verdict, Verdict::Fail);
        }
    }

    #[test]
    fn a_broken_driver_is_never_a_failure_of_the_app() {
        let (app, s) = (AppSpec::default(), scenario());
        let driver = Fake { refuses: true, bug: true, ..Fake::default() };
        let result = lab(&driver, &app, &s).run(&plan(&s), &|_| {});
        assert_eq!(result.verdict, Verdict::CouldNotCheck);
        assert_eq!(result.runs[0].doubt.as_deref(), Some("not enough memory"));
    }

    #[test]
    fn nothing_checked_is_not_a_pass() {
        let (app, driver) = (AppSpec::default(), Fake::default());
        let mut s = scenario();
        s.rules.clear();
        assert_eq!(lab(&driver, &app, &s).run(&plan(&s), &|_| {}).verdict, Verdict::CouldNotCheck);
        let s = scenario();
        assert_eq!(lab(&driver, &app, &s).run(&[], &|_| {}).verdict, Verdict::CouldNotCheck);

        // One rule holds, the other one is about an event that never comes.
        let mut s = scenario();
        let mut other = s.rules[0].clone();
        other.name = "about nothing".into();
        if let fauxphone_model::RuleKind::NeverAfter { after, .. } = &mut other.kind {
            after.kind = "never seen".into();
        }
        s.rules.push(other);
        let result = lab(&driver, &app, &s).run(&plan(&s), &|_| {});
        assert_eq!(result.verdict, Verdict::CouldNotCheck);
        assert_eq!(result.never_exercised, ["about nothing"]);
    }

    #[test]
    fn a_required_fidelity_is_respected() {
        let (app, driver) = (AppSpec::default(), Fake::default());
        let mut s = scenario();
        s.require.insert(Capability::Network, Fidelity::Real);
        let result = lab(&driver, &app, &s).run(&plan(&s), &|_| {});
        assert_eq!(result.verdict, Verdict::CouldNotCheck);
        assert_eq!(result.lowest_fidelity.unwrap().1, Fidelity::Approximate);
    }

    #[test]
    fn waiting_for_an_event_moves_the_next_steps() {
        let (app, driver) = (AppSpec::default(), Fake::default());
        let mut s = scenario();
        let wait = |kind: &str| Step {
            at_ms: 100,
            action: Action::WaitFor {
                event: serde_json::from_value(serde_json::json!({"kind": kind})).unwrap(),
                timeout_ms: 5000,
            },
        };
        s.before.push(wait("sent"));
        let r = lab(&driver, &app, &s).run_one(&plan(&s)[0]);
        assert_eq!(r.verdict, Verdict::Pass, "{r:#?}");
        let at = |kind: &str| r.events.iter().find(|e| e.kind == kind).unwrap().at.as_millis();
        // The first "sent" is at 1000; the moment is 3000 - 100 later.
        assert!((3900..3960).contains(&at("moment")), "{}", at("moment"));

        // "sent" was already read when the wait begins, and nothing was done since: the wait ends at once.
        s.before[1].at_ms = 1500;
        let r = lab(&driver, &app, &s).run_one(&plan(&s)[0]);
        assert_eq!(r.events.iter().find(|e| e.kind == "moment").unwrap().at.as_millis(), 3000, "{r:#?}");
        s.before[1] = wait("never");
        let r = lab(&driver, &app, &s).run_one(&plan(&s)[0]);
        assert_eq!(r.verdict, Verdict::CouldNotCheck);
        assert_eq!(r.doubt.unwrap(), "*/never did not come in 5000 ms of world time");
    }

    #[test]
    fn a_late_computer_is_a_doubt() {
        let (app, s) = (AppSpec::default(), scenario());
        let driver = Fake { late: Time::from_millis(3000), ..Fake::default() };
        let r = lab(&driver, &app, &s).run_one(&plan(&s)[0]);
        assert_eq!(r.verdict, Verdict::CouldNotCheck, "{r:?}");
    }
}

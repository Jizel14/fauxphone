//! One file with all that is needed to replay a failure, except the app itself: only the fingerprint of its files.

use crate::futures::Plan;
use crate::lab::{Lab, RunResult};
use crate::shrink::shrink;
use fauxphone_model::{AppSpec, DriverInfo, Event, RuleStatus, Scenario, ServiceSpec, Step, Time, Verdict};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeMap;

pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capsule {
    pub format: u32,
    /// Version of Fauxphone that wrote it.
    pub written_by: String,
    /// Name of the build in the project file.
    pub build: String,
    pub app: AppSpec,
    pub services: Vec<ServiceSpec>,
    pub driver: DriverInfo,
    /// The scenario, shortened. Its `futures` are gone: `plan` is the only one.
    pub scenario: Scenario,
    pub plan: Plan,
    pub rule: String,
    pub message: String,
    /// The timeline of the shortened failure.
    pub events: Vec<Event>,
    pub shrinking: Shrinking,
    /// Fingerprints of the programs, to know at replay whether it is the same build. Not a security check.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shrinking {
    pub steps_before: usize,
    pub steps_after: usize,
    pub runs: usize,
    pub complete: bool,
    /// How often the short version failed when it was run again: (failures, tries).
    pub confirmed: (u32, u32),
}

/// What shrinking gave: a scenario and plan that still break the same rule, and their last failing run.
pub struct Minimal {
    pub scenario: Scenario,
    pub result: RunResult,
    pub shrinking: Shrinking,
}

/// Shortens the failure of `failed`: fewer steps before and after the moment, and an earlier end.
///
/// Returns `None` when the failure did not come back even once with the full sequence: it cannot be replayed, and the
/// report must say so instead of showing a capsule.
pub fn minimise(lab: &Lab, failed: &RunResult, budget: usize, confirm: u32) -> Option<Minimal> {
    let rule = failed.broken_rule()?.0.to_string();
    let before = lab.scenario.before.len();
    // A step of the way to the moment and a step after it are shrunk together.
    let all: Vec<(bool, Step)> = (lab.scenario.before.iter().map(|s| (true, s.clone())))
        .chain(failed.plan.steps.iter().map(|s| (false, s.clone())))
        .collect();
    let build = |items: &[(bool, Step)], scenario: &Scenario| {
        let of = |b: bool| items.iter().filter(|(x, _)| *x == b).map(|(_, s)| s.clone()).collect::<Vec<_>>();
        let scenario = Scenario { before: of(true), futures: None, after: of(false), ..scenario.clone() };
        let plan = Plan { steps: of(false), ..failed.plan.clone() };
        (scenario, plan)
    };
    let last = RefCell::new(None);
    let still_fails = |scenario: Scenario, plan: Plan| {
        let r = Lab { scenario: &scenario, redactor: lab.redactor.clone(), work_dir: lab.work_dir.clone(), ..*lab }
            .run_one(&plan);
        let same = r.verdict == Verdict::Fail && r.broken_rule().is_some_and(|(name, _)| name == rule);
        if same {
            *last.borrow_mut() = Some((scenario, r));
        }
        same
    };

    let (scenario, plan) = build(&all, lab.scenario);
    if !still_fails(scenario, plan) {
        return None;
    }
    let short = shrink(&all, budget, |items| {
        let (scenario, plan) = build(items, lab.scenario);
        still_fails(scenario, plan)
    });
    let (mut scenario, plan) = build(&short.items, lab.scenario);

    // Nothing after the failure is useful. Keep two seconds, and only if it still fails.
    let mut runs = short.runs + 1;
    let broken_at = last.borrow().as_ref().and_then(|(_, r)| broken_at(r));
    if let Some(at) = broken_at {
        let end_ms = at.as_millis() + 2000;
        if end_ms < scenario.end_ms {
            runs += 1;
            let earlier = Scenario { end_ms, ..scenario.clone() };
            if still_fails(earlier.clone(), plan.clone()) {
                scenario = earlier;
            }
        }
    }
    let failures = (0..confirm).filter(|_| still_fails(scenario.clone(), plan.clone())).count() as u32;
    let (scenario, result) = last.into_inner()?;
    let shrinking = Shrinking {
        steps_before: before + failed.plan.steps.len(),
        steps_after: short.items.len(),
        runs: runs + confirm as usize,
        complete: short.complete,
        confirmed: (failures, confirm),
    };
    Some(Minimal { scenario, result, shrinking })
}

/// When the rule was broken, from the moment.
fn broken_at(r: &RunResult) -> Option<Time> {
    let moment = r.events.iter().find(|e| e.source == Event::ENGINE && e.kind == "moment")?.at;
    let at = r.outcomes.iter().find_map(|o| match &o.status {
        RuleStatus::Broken { event_index: Some(i), .. } => r.events.get(*i).map(|e| e.at),
        _ => None,
    });
    at.map(|t| t - moment)
}

/// FNV-1a, 64 bits. Enough to notice another build, not a protection against anyone.
pub fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3));
    format!("fnv1a-{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, scenario};
    use crate::futures::plan;
    use crate::redact::Redactor;

    #[test]
    fn a_failure_is_shortened_and_still_fails() {
        let (app, s, driver) = (AppSpec::default(), scenario(), Fake { bug: true, ..Fake::default() });
        let lab = Lab {
            driver: &driver,
            app: &app,
            services: &[],
            scenario: &s,
            work_dir: std::env::temp_dir().join("fauxphone-core-tests"),
            memory_mb: 1,
            redactor: Redactor::default(),
            jobs: 1,
        };
        let failed = lab.run(&plan(&s), &|_| {}).runs.into_iter().rfind(|r| r.verdict == Verdict::Fail).unwrap();
        assert_eq!(failed.plan.steps.len(), 4);
        let m = minimise(&lab, &failed, 100, 3).unwrap();
        let kinds: Vec<_> = m.result.plan.steps.iter().map(|s| s.action.to_string()).collect();
        assert_eq!(kinds.len(), 3, "{kinds:?}");
        assert_eq!((m.shrinking.steps_before, m.shrinking.steps_after), (5, 4));
        assert_eq!(m.shrinking.confirmed, (3, 3));
        assert!(m.scenario.end_ms < s.end_ms);
        assert_eq!(m.scenario.before.len(), 1, "launch is needed");
    }

    #[test]
    fn fingerprint_is_the_published_function() {
        assert_eq!(fingerprint(b"a"), "fnv1a-af63dc4c8601ec8c");
    }
}

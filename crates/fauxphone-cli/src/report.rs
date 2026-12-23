//! Reports for people (terminal) and for machines (JSON, JUnit).

use fauxphone_core::capsule::Capsule;
use fauxphone_core::lab::{RunResult, ScenarioResult};
use fauxphone_model::{Event, RuleStatus, Verdict};
use std::fmt::Write;

pub fn future_name(r: &RunResult) -> String {
    let what = if r.plan.faults.is_empty() { "no fault".into() } else { r.plan.faults.join(" + ") };
    format!("future {:>2}: {what}", r.plan.index)
}

pub fn future_line(r: &RunResult) -> String {
    let why = r.broken_rule().map(|(rule, message)| format!("  [{rule}] {message}"));
    let why = why.or_else(|| r.doubt.as_ref().map(|d| format!("  {d}"))).unwrap_or_default();
    format!("  {:<15} {}{why}", r.verdict.to_string(), future_name(r))
}

pub fn summary(s: &ScenarioResult) -> String {
    let count = |v| s.runs.iter().filter(|r| r.verdict == v).count();
    let mut out = format!(
        "{}: {} ({} futures: {} pass, {} fail, {} could not check)\n",
        s.scenario,
        s.verdict.to_string().to_uppercase(),
        s.runs.len(),
        count(Verdict::Pass),
        count(Verdict::Fail),
        count(Verdict::CouldNotCheck)
    );
    if let Some((capability, fidelity, reason)) = &s.lowest_fidelity {
        let _ = writeln!(out, "  least faithful part: {capability} is {fidelity} ({reason})");
    }
    for rule in &s.never_exercised {
        let _ = writeln!(out, "  this rule was never exercised, so it proved nothing: {rule}");
    }
    out
}

pub fn timeline(events: &[Event]) -> String {
    events.iter().filter(|e| e.kind != "log").map(|e| format!("    {e}\n")).collect()
}

pub fn capsule(c: &Capsule) -> String {
    let s = &c.shrinking;
    let mut out = format!(
        "  shrunk from {} to {} steps in {} runs{}; it failed again {} times out of {}\n",
        s.steps_before,
        s.steps_after,
        s.runs,
        if s.complete { "" } else { " (budget reached, a shorter one may exist)" },
        s.confirmed.0,
        s.confirmed.1
    );
    out += &timeline(&c.events);
    let _ = writeln!(out, "    => {}: {}", c.rule, c.message);
    out
}

pub fn junit(results: &[ScenarioResult]) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites>\n");
    for s in results {
        // A scenario may be in doubt although each future passed; that must be visible in tools that read only this file.
        let doubt =
            (s.verdict == Verdict::CouldNotCheck && s.runs.iter().all(|r| r.verdict == Verdict::Pass)).then(|| match s
                .never_exercised
                .as_slice()
            {
                [] => "no future was run".to_string(),
                rules => format!("rules never exercised: {}", rules.join(", ")),
            });
        let count = |v| s.runs.iter().filter(|r| r.verdict == v).count();
        let _ = writeln!(
            out,
            "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\">",
            xml(&s.scenario),
            s.runs.len() + doubt.iter().len(),
            count(Verdict::Fail),
            count(Verdict::CouldNotCheck) + doubt.iter().len()
        );
        for r in &s.runs {
            let time = (r.cost.to_moment + r.cost.future).as_secs_f64();
            let _ = write!(out, "    <testcase name=\"{}\" time=\"{time:.3}\"", xml(&future_name(r)));
            let detail = match r.verdict {
                Verdict::Pass => None,
                Verdict::Fail => {
                    let (rule, message) = r.broken_rule().unwrap_or(("unknown", ""));
                    Some(("failure", format!("{rule}: {message}")))
                }
                Verdict::CouldNotCheck => Some(("error", r.doubt.clone().unwrap_or_default())),
            };
            match detail {
                None => out += "/>\n",
                Some((tag, message)) => {
                    let text = xml(&timeline(&r.events));
                    let _ = writeln!(out, "><{tag} message=\"{}\">{text}</{tag}></testcase>", xml(&message));
                }
            }
        }
        if let Some(d) = doubt {
            let _ = writeln!(out, "    <testcase name=\"scenario\"><error message=\"{}\"/></testcase>", xml(&d));
        }
        out += "  </testsuite>\n";
    }
    out + "</testsuites>\n"
}

fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            // Not allowed in XML 1.0, even escaped.
            c if c.is_control() && !matches!(c, '\n' | '\t') => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

/// Rules with their state, for a replay.
pub fn rules(r: &RunResult) -> String {
    let line = |o: &fauxphone_model::RuleOutcome| match &o.status {
        RuleStatus::Held => format!("  held: {}\n", o.rule),
        RuleStatus::NotExercised => format!("  not exercised: {}\n", o.rule),
        RuleStatus::Broken { message, .. } => format!("  BROKEN: {}: {message}\n", o.rule),
    };
    r.outcomes.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fauxphone_core::futures::Plan;
    use fauxphone_core::lab::Cost;
    use fauxphone_model::DriverInfo;

    fn result(runs: Vec<Verdict>, verdict: Verdict) -> ScenarioResult {
        let run = |(i, verdict)| RunResult {
            plan: Plan { index: i as u32, seed: 0, faults: vec!["a < b".into()], steps: vec![] },
            verdict,
            outcomes: vec![],
            doubt: (verdict == Verdict::CouldNotCheck).then(|| "no \"memory\"".into()),
            events: vec![],
            cost: Cost::default(),
        };
        ScenarioResult {
            scenario: "s".into(),
            verdict,
            driver: DriverInfo { name: "d".into(), version: "0".into(), capabilities: vec![] },
            lowest_fidelity: None,
            never_exercised: vec![],
            runs: runs.into_iter().enumerate().map(run).collect(),
        }
    }

    #[test]
    fn junit_shows_a_doubt_as_an_error() {
        let x = junit(&[result(vec![Verdict::Pass, Verdict::CouldNotCheck], Verdict::CouldNotCheck)]);
        assert!(x.contains(r#"tests="2" failures="0" errors="1""#), "{x}");
        assert!(x.contains("a &lt; b") && x.contains("no &quot;memory&quot;"), "{x}");
        let empty = junit(&[result(vec![], Verdict::CouldNotCheck)]);
        assert!(empty.contains(r#"tests="1" failures="0" errors="1""#), "{empty}");
    }
}

//! Checks rules on a finished timeline.

use fauxphone_model::{Event, EventMatch, Rule, RuleKind, RuleOutcome, RuleStatus, Time};

/// Name of the rule that is always checked: an app that ends by itself with an error is a failure.
pub const NO_CRASH: &str = "the app does not crash";

/// `events` are in order; `end` is when the timeline was closed.
pub fn check(rules: &[Rule], events: &[Event], end: Time) -> Vec<RuleOutcome> {
    rules.iter().map(|r| RuleOutcome { rule: r.name.clone(), status: check_one(&r.kind, events, end) }).collect()
}

/// `Some` when the app ended by itself with an error. Drivers write `exited` with `expected` and `ok`.
pub fn crash(events: &[Event]) -> Option<RuleOutcome> {
    let is_crash = |e: &&Event| {
        e.source == "app"
            && e.kind == "exited"
            && e.data.get("expected") == Some(&false.into())
            && e.data.get("ok") == Some(&false.into())
    };
    let (i, e) = events.iter().enumerate().find(|(_, e)| is_crash(e))?;
    let message = format!("the app ended by itself at {}: {}", e.at, e.signature());
    Some(RuleOutcome { rule: NO_CRASH.into(), status: RuleStatus::Broken { event_index: Some(i), message } })
}

fn check_one(kind: &RuleKind, events: &[Event], end: Time) -> RuleStatus {
    match kind {
        RuleKind::Always { event, has } => {
            let mut seen = false;
            for (i, e) in events.iter().enumerate().filter(|(_, e)| event.matches(e)) {
                seen = true;
                if let Some((k, v)) = has.iter().find(|(k, v)| e.data.get(*k) != Some(v)) {
                    let got = e.data.get(k).map_or("nothing".to_string(), |x| x.to_string());
                    return broken(Some(i), format!("{event} at {} has {k} = {got}, expected {v}", e.at));
                }
            }
            if seen { RuleStatus::Held } else { RuleStatus::NotExercised }
        }
        RuleKind::NeverAfter { event, after, until, grace_ms } => {
            let mut since: Option<Time> = None;
            let mut exercised = false;
            for (i, e) in events.iter().enumerate() {
                if after.matches(e) {
                    // A second `after` does not give a new grace.
                    since = since.or(Some(e.at));
                    exercised = true;
                } else if until.as_ref().is_some_and(|u| u.matches(e)) {
                    since = None;
                } else if let Some(t) = since
                    && event.matches(e)
                    && e.at > t + Time::from_millis(*grace_ms)
                {
                    return broken(Some(i), format!("{event} at {}, {} after {after}", e.at, e.at - t));
                }
            }
            if exercised { RuleStatus::Held } else { RuleStatus::NotExercised }
        }
        RuleKind::EventuallyWithin { event, after, within_ms } => {
            let within = Time::from_millis(*within_ms);
            let starts: Vec<(usize, Time)> = match after {
                None => vec![(0, Time::ZERO)],
                Some(a) => events.iter().enumerate().filter(|(_, e)| a.matches(e)).map(|(i, e)| (i, e.at)).collect(),
            };
            let mut held = false;
            for (from, at) in starts {
                let limit = at + within;
                if events[from.min(events.len())..].iter().any(|e| event.matches(e) && e.at >= at && e.at <= limit) {
                    held = true;
                } else if limit <= end {
                    let origin = after.as_ref().map_or("the start".to_string(), EventMatch::to_string);
                    return broken(None, format!("no {event} within {within} of {origin} at {at}"));
                }
                // Otherwise the timeline was closed before the limit: this one proved nothing.
            }
            if held { RuleStatus::Held } else { RuleStatus::NotExercised }
        }
    }
}

fn broken(event_index: Option<usize>, message: String) -> RuleStatus {
    RuleStatus::Broken { event_index, message }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(ms: u64, kind: &str) -> Event {
        Event::new(Time::from_millis(ms), "app", kind)
    }

    fn m(kind: &str) -> EventMatch {
        EventMatch { kind: kind.into(), ..Default::default() }
    }

    fn never(grace_ms: u64, until: Option<&str>) -> RuleKind {
        RuleKind::NeverAfter { event: m("sent"), after: m("stop"), until: until.map(m), grace_ms }
    }

    fn is_broken(s: RuleStatus) -> bool {
        matches!(s, RuleStatus::Broken { .. })
    }

    const END: Time = Time::from_millis(10_000);

    #[test]
    fn never_after() {
        assert_eq!(check_one(&never(0, None), &[ev(1, "sent")], END), RuleStatus::NotExercised);
        assert_eq!(check_one(&never(0, None), &[ev(1, "sent"), ev(2, "stop")], END), RuleStatus::Held);
        assert!(is_broken(check_one(&never(0, None), &[ev(2, "stop"), ev(3, "sent")], END)));
        assert_eq!(check_one(&never(5, None), &[ev(2, "stop"), ev(7, "sent")], END), RuleStatus::Held);
        // Repeating "stop" does not move the grace.
        assert!(is_broken(check_one(&never(5, None), &[ev(2, "stop"), ev(6, "stop"), ev(8, "sent")], END)));
        let restarted = [ev(2, "stop"), ev(3, "start"), ev(4, "sent")];
        assert_eq!(check_one(&never(0, Some("start")), &restarted, END), RuleStatus::Held);
    }

    #[test]
    fn eventually_within() {
        let rule = RuleKind::EventuallyWithin { event: m("done"), after: Some(m("ask")), within_ms: 1000 };
        assert_eq!(check_one(&rule, &[], END), RuleStatus::NotExercised);
        assert_eq!(check_one(&rule, &[ev(5, "ask"), ev(900, "done")], END), RuleStatus::Held);
        assert!(is_broken(check_one(&rule, &[ev(5, "ask"), ev(2000, "done")], END)));
        assert!(is_broken(check_one(&rule, &[ev(5, "ask"), ev(9, "done"), ev(20, "ask")], END)));
        // The end came before the limit.
        assert_eq!(check_one(&rule, &[ev(9_500, "ask")], END), RuleStatus::NotExercised);
        let from_start = RuleKind::EventuallyWithin { event: m("done"), after: None, within_ms: 1000 };
        assert!(is_broken(check_one(&from_start, &[], END)));
    }

    #[test]
    fn always() {
        let has = serde_json::json!({"ok": true}).as_object().unwrap().clone();
        let rule = RuleKind::Always { event: m("answer"), has };
        assert_eq!(check_one(&rule, &[ev(1, "other")], END), RuleStatus::NotExercised);
        assert_eq!(check_one(&rule, &[ev(1, "answer").with("ok", true)], END), RuleStatus::Held);
        assert!(is_broken(check_one(&rule, &[ev(1, "answer")], END)));
    }

    #[test]
    fn crash_is_only_an_unexpected_error() {
        let exit = |expected: bool, ok: bool| ev(1, "exited").with("expected", expected).with("ok", ok);
        assert!(crash(&[exit(false, false)]).is_some());
        assert!(crash(&[exit(true, false), exit(false, true)]).is_none());
    }
}

//! Draws the futures of a scenario. Pure: the same scenario and seed always give the same list.

use crate::rng::Rng;
use fauxphone_model::{Millis, Scenario, Step};
use serde::{Deserialize, Serialize};

/// One continuation from the moment. Step times count from the moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub index: u32,
    pub seed: u64,
    /// Names of the faults, for the report.
    pub faults: Vec<String>,
    pub steps: Vec<Step>,
}

/// Future 0 has no fault: if it is red, the scenario itself is broken or the bug needs no fault. Then each fault alone,
/// because a single cause is the easiest to understand. Then combinations.
pub fn plan(scenario: &Scenario) -> Vec<Plan> {
    let Some(f) = &scenario.futures else {
        return vec![Plan { index: 0, seed: scenario.seed, faults: vec![], steps: sorted(scenario.after.clone()) }];
    };
    (0..f.count)
        .map(|index| {
            let mut rng = Rng::stream(scenario.seed, index as u64);
            let seed = rng.next();
            let mut left: Vec<usize> = (0..f.faults.len()).collect();
            let chosen: Vec<usize> = match index as usize {
                0 => vec![],
                i if i <= left.len() => vec![i - 1],
                _ => {
                    let most = (f.max_faults as usize).min(left.len()) as u64;
                    let n = rng.between(most.min(2), most);
                    (0..n).map(|_| left.remove(rng.between(0, left.len() as u64 - 1) as usize)).collect()
                }
            };
            let mut steps = scenario.after.clone();
            for &c in &chosen {
                let mut at_ms = 0;
                for s in &f.faults[c].steps {
                    at_ms += match s.after_ms {
                        Millis::Fixed(ms) => ms,
                        Millis::Between(a, b) => rng.between(a, b),
                    };
                    steps.push(Step { at_ms, action: s.action.clone() });
                }
            }
            let faults = chosen.iter().map(|&c| f.faults[c].name.clone()).collect();
            Plan { index, seed, faults, steps: sorted(steps) }
        })
        .collect()
}

fn sorted(mut steps: Vec<Step>) -> Vec<Step> {
    steps.sort_by_key(|s| s.at_ms);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::scenario;

    #[test]
    fn the_same_seed_gives_the_same_futures() {
        let s = scenario();
        assert_eq!(plan(&s), plan(&s));
        let mut other = s.clone();
        other.seed += 1;
        assert_ne!(plan(&s), plan(&other));
    }

    #[test]
    fn first_no_fault_then_each_fault_alone_then_several() {
        let plans = plan(&scenario());
        assert_eq!(plans.len(), 12);
        assert!(plans[0].faults.is_empty());
        assert_eq!(plans[1].faults, ["cut"]);
        assert_eq!(plans[2].faults, ["jump"]);
        assert!(plans[3..].iter().all(|p| p.faults.len() == 2));
        assert!(plans.iter().all(|p| p.steps.is_sorted_by_key(|s| s.at_ms)));
    }
}

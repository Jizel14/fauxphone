//! Makes a failing list shorter while it still fails.

use std::collections::HashMap;

/// Delta debugging (Zeller and Hildebrandt, "Simplifying and isolating failure-inducing input", 2002).
///
/// `fails` runs a candidate and says whether the same failure is still there. The answer of a candidate is kept, so the
/// same one never runs twice. The result fails, and removing any single element of it does not (as far as `fails` is
/// repeatable). `budget` limits the number of runs.
pub fn shrink<T: Clone>(items: &[T], budget: usize, mut fails: impl FnMut(&[T]) -> bool) -> Shrunk<T> {
    let mut kept: Vec<usize> = (0..items.len()).collect();
    let mut known: HashMap<Vec<usize>, bool> = HashMap::new();
    let mut runs = 0;
    let mut parts = 2;
    let mut complete = true;
    while !kept.is_empty() {
        let size = kept.len().div_ceil(parts);
        let mut smaller = None;
        for skip in 0..kept.len().div_ceil(size) {
            let candidate: Vec<usize> =
                kept.iter().enumerate().filter(|(i, _)| i / size != skip).map(|(_, &x)| x).collect();
            let failed = match known.get(&candidate) {
                Some(&k) => k,
                None if runs >= budget => {
                    complete = false;
                    continue;
                }
                None => {
                    runs += 1;
                    let list: Vec<T> = candidate.iter().map(|&i| items[i].clone()).collect();
                    let r = fails(&list);
                    known.insert(candidate.clone(), r);
                    r
                }
            };
            if failed {
                smaller = Some(candidate);
                break;
            }
        }
        match smaller {
            Some(s) => {
                kept = s;
                parts = (parts - 1).max(2);
            }
            None if size == 1 => break,
            None => parts = (parts * 2).min(kept.len()),
        }
    }
    Shrunk { items: kept.into_iter().map(|i| items[i].clone()).collect(), runs, complete }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shrunk<T> {
    pub items: Vec<T>,
    pub runs: usize,
    /// False when the budget ended first: a shorter list may exist.
    pub complete: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_what_is_needed() {
        let items: Vec<u32> = (0..20).collect();
        let s = shrink(&items, 500, |l| l.contains(&3) && l.contains(&17));
        assert_eq!(s.items, [3, 17]);
        assert!(s.complete);
    }

    #[test]
    fn a_failure_without_cause_shrinks_to_nothing() {
        assert_eq!(shrink(&[1, 2, 3], 100, |_| true).items, Vec::<i32>::new());
    }

    #[test]
    fn stops_at_the_budget_and_says_so() {
        let items: Vec<u32> = (0..20).collect();
        let s = shrink(&items, 3, |l| l.len() == 20);
        assert_eq!((s.runs, s.complete, s.items.len()), (3, false, 20));
    }
}

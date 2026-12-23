use serde::{Deserialize, Serialize};
use std::fmt;

/// The result of a run. There is no fourth value: what is not known is `could_not_check`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    CouldNotCheck,
}

impl Verdict {
    /// Joins the verdicts of independent runs. A failure wins, then a doubt; nothing at all is a doubt.
    pub fn all(verdicts: impl IntoIterator<Item = Verdict>) -> Verdict {
        let mut result = None;
        for v in verdicts {
            result = Some(match (result, v) {
                (Some(Verdict::Fail), _) | (_, Verdict::Fail) => Verdict::Fail,
                (Some(Verdict::CouldNotCheck), _) | (_, Verdict::CouldNotCheck) => Verdict::CouldNotCheck,
                _ => Verdict::Pass,
            });
        }
        result.unwrap_or(Verdict::CouldNotCheck)
    }

    pub fn exit_code(self) -> u8 {
        match self {
            Verdict::Pass => 0,
            Verdict::Fail => 1,
            Verdict::CouldNotCheck => 3,
        }
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Verdict::Pass => "pass",
            Verdict::Fail => "fail",
            Verdict::CouldNotCheck => "could not check",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleStatus {
    /// Checked against at least one event that could have broken it.
    Held,
    Broken {
        event_index: Option<usize>,
        message: String,
    },
    /// The events the rule talks about never happened, so it proved nothing.
    NotExercised,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleOutcome {
    pub rule: String,
    pub status: RuleStatus,
}

#[cfg(test)]
mod tests {
    use super::Verdict::{self, *};

    #[test]
    fn verdicts_join_honestly() {
        assert_eq!(Verdict::all([]), CouldNotCheck);
        assert_eq!(Verdict::all([Pass, Pass]), Pass);
        assert_eq!(Verdict::all([Pass, CouldNotCheck, Pass]), CouldNotCheck);
        assert_eq!(Verdict::all([CouldNotCheck, Fail, Pass]), Fail);
    }
}

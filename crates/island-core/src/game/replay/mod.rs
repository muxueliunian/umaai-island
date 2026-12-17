//! 台服实录的连续验算与各子系统的独立对照。

mod continuous;

pub use continuous::{ReplayReport, verify_recording};

#[cfg(test)]
mod commands;
#[cfg(test)]
mod reference;
#[cfg(test)]
mod training;

#[cfg(test)]
pub(super) use reference::{GAINS, SPENT, game_for_replay, plan, tickets};

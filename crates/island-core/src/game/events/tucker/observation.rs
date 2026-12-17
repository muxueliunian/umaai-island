//! 区分实录和模型抽样。只允许输入当前阶段已经可见的一次判定。

use anyhow::{Result, ensure};
use rand::Rng;
use serde::{Deserialize, Serialize};
use umasim::game::FriendOutState;

use super::{IslandGame, Tucker, draw_repeat};
use crate::config::EventRules;
use crate::game::Stage;

/// 首遇后一次成功同训的重复事件结果。满干劲时，实录无法区分有无升档抽签命中。
#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TuckerRepeat {
    /// 未发生重复事件。
    Miss,
    /// 发生重复事件，未抽中升干劲。
    Steady,
    /// 发生重复事件且抽中升干劲。
    Raised,
    /// 实录中发生了重复事件，发生前已达干劲上限。
    Capped,
}

impl TuckerRepeat {
    fn validate(self, motivation: i32) -> Result<()> {
        ensure!((1..=5).contains(&motivation), "塔克事件前干劲越界");
        ensure!(
            self == Self::Miss || (self == Self::Capped) == (motivation == 5),
            "塔克重复事件的封顶记录与当前干劲不符"
        );
        Ok(())
    }
}

/// 一次判定的即时信息。命中与未命中都留一条。
#[derive(Debug, Copy, Clone, Eq, PartialEq, Serialize)]
pub struct TuckerCheck<T> {
    /// 游戏回合，从 1 开始。
    pub day: u8,
    /// 判定前塔克的牵绊。
    pub bond: i32,
    /// 判定前的干劲，5 为上限。
    pub motivation: i32,
    /// 为真表示由实录提供，为假表示由模型抽签。
    pub observed: bool,
    /// 本次判定的结果。
    pub outcome: T,
}

/// 本回合已完成的塔克判定。空值表示尚未判定或不具备条件。
#[derive(Debug, Default, Copy, Clone, Eq, PartialEq, Serialize)]
pub struct TuckerReport {
    /// 首遇后至外出解锁期间，每回合开始时至多一次。
    pub unlock: Option<TuckerCheck<bool>>,
    /// 首遇后实际成功同训的回合，行动后至多一次。
    pub repeat: Option<TuckerCheck<TuckerRepeat>>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Observations {
    unlock: Option<bool>,
    repeat: Option<TuckerRepeat>,
    report: TuckerReport,
}

impl Tucker {
    fn register<T: Copy + Eq>(dest: &mut Option<T>, input: T) -> Result<()> {
        ensure!(
            dest.is_none_or(|previous| previous == input),
            "塔克实录与同一阶段已登记的结果冲突"
        );
        *dest = Some(input);
        Ok(())
    }

    fn observe_repeat(&mut self, state: FriendOutState, motivation: i32, outcome: TuckerRepeat) -> Result<()> {
        ensure!(
            self.queued.is_some() && !matches!(state, FriendOutState::UnClicked | FriendOutState::Away),
            "当前没有塔克重复事件判定"
        );
        outcome.validate(motivation)?;
        Self::register(&mut self.checks.repeat, outcome)
    }

    fn resolve<T>(
        day: u8,
        bond: i32,
        motivation: i32,
        input: &mut Option<T>,
        draw: impl FnOnce() -> T,
    ) -> Result<TuckerCheck<T>> {
        ensure!((0..=100).contains(&bond), "塔克事件前牵绊越界");
        ensure!((1..=5).contains(&motivation), "塔克事件前干劲越界");
        Ok(TuckerCheck {
            day,
            bond,
            motivation,
            observed: input.is_some(),
            outcome: input.take().unwrap_or_else(draw),
        })
    }

    pub(super) fn check_unlock(
        &mut self,
        day: u8,
        bond: i32,
        motivation: i32,
        rules: &EventRules,
        rng: &mut impl Rng,
    ) -> Result<bool> {
        let check = Self::resolve(day, bond, motivation, &mut self.checks.unlock, || {
            let rate = if bond >= 60 {
                rules.unlock_high
            } else {
                rules.unlock_low
            };
            rng.random_range(0..100u8) < rate
        })?;
        self.checks.report.unlock = Some(check);
        Ok(check.outcome)
    }

    pub(super) fn check_repeat(
        &mut self,
        day: u8,
        bond: i32,
        motivation: i32,
        rules: &EventRules,
        rng: &mut impl Rng,
    ) -> Result<TuckerRepeat> {
        if let Some(outcome) = self.checks.repeat {
            outcome.validate(motivation)?;
        }
        let check = Self::resolve(day, bond, motivation, &mut self.checks.repeat, || {
            draw_repeat(rules.repeat, rules.great, || rng.random_range(0..100u8))
        })?;
        self.checks.report.repeat = Some(check);
        Ok(check.outcome)
    }
}

impl IslandGame {
    /// 读取本回合已经完成的判定，不揭示未结算的抽签或待处理输入。
    pub fn tucker_report(&self) -> TuckerReport {
        self.tucker.checks.report
    }

    /// 首遇后且仍未解锁时，在本回合 Begin 执行前登记已知解锁结果。
    pub fn set_observed_tucker_unlock(&mut self, day: u8, hit: bool) -> Result<()> {
        self.require_observed()?;
        ensure!(
            self.day()? == day && self.stage == Stage::Begin && !self.board_ready && self.tucker.started != day,
            "当前不能登记 T{day} 的塔克解锁结果"
        );
        ensure!(
            self.base.friend.out_state == FriendOutState::BeforeUnlock,
            "当前没有塔克解锁判定"
        );
        Tucker::register(&mut self.tucker.checks.unlock, hit)
    }

    pub(in crate::game) fn awaits_tucker_repeat(&self) -> bool {
        self.tucker.queued.is_some()
            && !matches!(
                self.base.friend.out_state,
                FriendOutState::UnClicked | FriendOutState::Away
            )
    }

    /// 在实际成功同训后的 End 执行前登记重复事件结果。首遇不接受此输入。
    pub fn set_observed_tucker_repeat(&mut self, day: u8, outcome: TuckerRepeat) -> Result<()> {
        self.require_observed()?;
        ensure!(
            self.day()? == day && self.stage == Stage::End && self.event_progress.last_end != day,
            "当前不能登记 T{day} 的塔克重复事件"
        );
        self.tucker
            .observe_repeat(self.base.friend.out_state, self.base.uma.motivation, outcome)
    }
}

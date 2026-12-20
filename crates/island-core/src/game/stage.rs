//! 稳定的阶段编号只标识位置。计划、发展 Pt 和领取状态由局面持有。
//! 阶段内互不重叠的操作。常规推进静态分派到空观察者。

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use anyhow::Result;
use rand::rngs::StdRng;
use umasim::game::{StageId, Trainer};

use super::IslandGame;
use crate::data::Plans;

/// 引擎一次调用执行一个阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    /// 开始回合，处理延期建设、赠券或清券。
    #[default]
    Begin,
    /// 执行本回合行动，记入发展 Pt 与消耗的岛训券。
    Train,
    /// 结算本回合的建设节点，合宿期间延期。
    End,
    /// 首期在行动前提交，续期在上一期评价后提交。
    Plan,
    /// 提交评价，切换下一期预算。
    CheckPoint,
    /// 发放本期评价回复并清零发展 Pt。
    Review,
}

impl Stage {
    // 在线决策时，End 中的待选事件和后四次规划都已用掉当天行动。
    pub(super) fn after_action(self, day: u8) -> bool {
        self == Self::End || (self == Self::Plan && day != Plans::FIRST_DAY)
    }
}

/// 行动或建设规划的决策时点。同日按实际执行顺序比较。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DecisionPoint {
    day: u8,
    phase: Phase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    OpeningPlan,
    Train,
    RenewalPlan,
}

impl DecisionPoint {
    /// 从引擎零基回合定位行动或规划。回合越界或当天没有相应规划时返回空。
    pub fn new(turn: i32, plan: bool) -> Option<Self> {
        if !(0..=crate::MAX_TURN).contains(&turn) {
            return None;
        }
        let day = u8::try_from(turn + 1).ok()?;
        if !plan {
            return Some(Self { day, phase: Phase::Train });
        }
        Plans::planning_days().find(|&(_, d)| d == day).map(|_| Self::plan(day))
    }

    fn plan(day: u8) -> Self {
        let phase = if Stage::Plan.after_action(day) {
            Phase::RenewalPlan
        } else {
            Phase::OpeningPlan
        };
        Self { day, phase }
    }

    /// 此决策所在的一基游戏回合。
    pub fn day(self) -> u8 {
        self.day
    }

    /// 本次规划将要提交的期次，从 1 开始。行动时点返回空。
    pub fn planning_period(self) -> Option<u8> {
        Plans::planning_days().find_map(|(period, day)| (Self::plan(day) == self).then_some(period))
    }

    /// 两次决策之间缺少的行动，以一基游戏回合表示。跨过规划或时序不递增时返回空值。
    pub fn intervening_actions(self, next: Self) -> Option<RangeInclusive<u8>> {
        if self >= next || Plans::planning_days().any(|(_, day)| self < Self::plan(day) && Self::plan(day) < next) {
            return None;
        }
        let first = self.day + u8::from(self.phase != Phase::OpeningPlan);
        let last = next.day - u8::from(next.phase != Phase::RenewalPlan);
        Some(first..=last)
    }
}

/// 单个阶段内可独立计时的操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageOperation {
    /// 执行一次 `Game::run_event`，含事件选项决策及效果结算，不含事件生成。
    Event,
    /// 枚举当前阶段的合法候选。
    ListActions,
    /// 训练员从候选中选择一项。
    SelectAction,
    /// 执行已选的行动或建设计划。
    ApplyDecision,
}

/// 同步执行操作并原样传递结果。
pub(super) trait Observer {
    /// 观测一次不含其他计时项的操作。
    fn observe<R>(&mut self, operation: StageOperation, run: impl FnOnce() -> R) -> R;
}

impl Observer for () {
    #[inline]
    fn observe<R>(&mut self, _: StageOperation, run: impl FnOnce() -> R) -> R {
        run()
    }
}

struct Timer<F>(F);

impl<F: FnMut(StageOperation, Duration)> Observer for Timer<F> {
    fn observe<R>(&mut self, operation: StageOperation, run: impl FnOnce() -> R) -> R {
        let start = Instant::now();
        let result = run();
        (self.0)(operation, start.elapsed());
        result
    }
}

impl IslandGame {
    /// 执行与 `Game::run_stage` 相同的当前阶段，返回执行的阶段，不调用 `next`。
    ///
    /// 每项操作完成后同步报告耗时，包含返回错误的操作。回调开销不计入该操作。
    pub fn profile_stage(
        &mut self,
        trainer: &impl Trainer<Self>,
        decision: &mut StdRng,
        record: impl FnMut(StageOperation, Duration),
    ) -> Result<Stage> {
        let stage = self.stage;
        self.stage_body(trainer, decision, &mut Timer(record))?;
        Ok(stage)
    }

    /// 同回合的下一阶段。返回空值时才换回合和重置随机流。
    pub(super) fn following_stage(&self) -> Option<Stage> {
        let window = self.construction.as_ref()?.window();
        let current = self.base.turn + 1;
        Some(match self.stage {
            Stage::Begin if window.is_some_and(|w| current == i32::from(w.planning_turn())) => Stage::Plan,
            Stage::Begin => Stage::Train,
            Stage::Plan if window.is_some_and(|w| current == i32::from(w.first_turn())) => Stage::Train,
            Stage::Train => Stage::End,
            Stage::End if window.is_some_and(|w| current == i32::from(w.check_point_turn())) => Stage::CheckPoint,
            Stage::CheckPoint => Stage::Review,
            Stage::Review if window.is_some() => Stage::Plan,
            Stage::End | Stage::Plan | Stage::Review => return None,
        })
    }
}

impl From<Stage> for StageId {
    fn from(stage: Stage) -> Self {
        Self::new(match stage {
            Stage::Begin => 0,
            Stage::Train => 1,
            Stage::End => 2,
            Stage::Plan => 3,
            Stage::CheckPoint => 4,
            Stage::Review => 5,
        })
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use umasim::game::Game;
    use umasim::trainer::RandomTrainer;

    use super::*;

    #[test]
    fn decision_intervals_exclude_endpoints_and_never_cross_planning() {
        let train = |turn| DecisionPoint::new(turn, false).unwrap();
        for (period, turn) in (1..).zip([2, 11, 23, 35, 47]) {
            let plan = DecisionPoint::new(turn, true).unwrap();
            assert_eq!(plan.planning_period(), Some(period));
            let prior = if turn == 2 { turn - 1 } else { turn };
            let (a, b) = (train(prior), train(prior + 1));
            assert!(a < plan && plan < b);
            assert!(a.intervening_actions(plan).unwrap().is_empty());
            assert!(plan.intervening_actions(b).unwrap().is_empty());
            assert!(a.intervening_actions(b).is_none());
            assert!(b.intervening_actions(a).is_none());
        }
        assert_eq!(
            train(10).intervening_actions(DecisionPoint::new(11, true).unwrap()),
            Some(12..=12)
        );
        assert_eq!(train(72).intervening_actions(train(74)), Some(74..=74));
        assert!(DecisionPoint::new(59, true).is_none());
        assert!(DecisionPoint::new(-1, false).is_none());
        assert!(DecisionPoint::new(78, false).is_none());
    }

    #[test]
    fn stage_ids_are_stable() {
        use Stage::*;
        for (number, stage) in (0..).zip([Begin, Train, End, Plan, CheckPoint, Review]) {
            assert_eq!(StageId::from(stage), StageId::new(number));
        }
    }

    #[test]
    fn observed_stages_preserve_the_game_and_decision_stream() -> Result<()> {
        let mut game = crate::game::test_game()?;
        let mut observed = game.clone();
        let mut rng = StdRng::seed_from_u64(9);
        let mut timed_rng = rng.clone();
        loop {
            let stage = game.stage;
            game.run_stage(&RandomTrainer, &mut rng)?;
            let mut operations = Vec::new();
            let timed = observed.profile_stage(&RandomTrainer, &mut timed_rng, |op, _| operations.push(op))?;
            assert_eq!(timed, stage);
            assert_eq!(game, observed);
            assert_eq!(rng, timed_rng);
            use StageOperation::*;
            match stage {
                Stage::Plan | Stage::Train => assert_eq!(operations, [ListActions, SelectAction, ApplyDecision]),
                Stage::Begin | Stage::End => assert!(operations.iter().all(|op| *op == Event)),
                Stage::Review | Stage::CheckPoint => assert!(operations.is_empty()),
            }
            if game.turn() == 2 && stage == Stage::End {
                break;
            }
            assert!(game.next() && observed.next());
        }
        Ok(())
    }
}

//! 稳定的阶段编号只标识位置。计划、发展 Pt 和领取状态由局面持有。

use umasim::game::StageId;

use super::IslandGame;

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

impl IslandGame {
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
    use super::*;

    #[test]
    fn stage_ids_are_stable() {
        use Stage::*;
        for (number, stage) in (0..).zip([Begin, Train, End, Plan, CheckPoint, Review]) {
            assert_eq!(StageId::from(stage), StageId::new(number));
        }
    }
}

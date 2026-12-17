//! 建设与行动共享同一条执行路径。行动资格在改变局面前检查。

use std::fmt::Display;

use anyhow::{Context, Result, ensure};
use rand::Rng;
use umasim::game::{ActionEnum, BaseAction};

use super::{BuildPlan, IslandGame, schedule::camp};

/// 一次建设提交或一次行动。普通训练及合宿训练共用五项下标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// 在建设窗口提交一份有序的完整计划。
    Plan(BuildPlan),
    /// 训练（0–4 对应速、耐、力、根、智）。
    Train(u8),
    /// 消耗一张岛训券。
    IslandTrain,
    /// 普通休息。
    Rest,
    /// 普通外出。
    Outing,
    /// 已解锁且有剩余段数的塔克外出。
    TuckerOuting,
    /// 合宿与 URA 训练日的无人岛外出。
    CampOuting,
    /// 保健室。
    Clinic,
    /// 自选比赛，包括必须补足的参赛场次。
    Race,
    /// 育成马的固定目标赛。
    TargetRace,
    /// URA 比赛。
    FinalRace,
}

impl Action {
    /// 返回游戏回合 T1–78 的指令编号。建设计划独立提交，没有主页指令编号。
    pub fn command_id(&self, turn: u8) -> Result<Option<u16>> {
        ensure!((1..=78).contains(&turn), "游戏回合越界 {turn}");
        let id = match *self {
            Self::Plan(_) => return Ok(None),
            Self::Train(i) => {
                let ids = if camp(turn) {
                    [3601, 3602, 3603, 3604, 3605]
                } else {
                    [101, 105, 102, 103, 106]
                };
                *ids.get(usize::from(i)).context("训练下标越界")?
            }
            Self::IslandTrain => 3101,
            Self::Rest => 701,
            Self::Outing => 301,
            Self::TuckerOuting => 390,
            Self::CampOuting => 3606,
            Self::Clinic => 801,
            Self::Race | Self::TargetRace | Self::FinalRace => 401,
        };
        Ok(Some(id))
    }
}

impl Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Plan(plan) => write!(f, "建设计划 {:?}", plan.targets()),
            Self::Train(idx) => write!(f, "训练{idx}"),
            Self::IslandTrain => write!(f, "岛训练"),
            Self::Rest => write!(f, "休息"),
            Self::Outing => write!(f, "普通外出"),
            Self::TuckerOuting => write!(f, "塔克外出"),
            Self::CampOuting => write!(f, "无人岛外出"),
            Self::Clinic => write!(f, "保健室"),
            Self::Race => write!(f, "自选比赛"),
            Self::TargetRace => write!(f, "目标比赛"),
            Self::FinalRace => write!(f, "URA 比赛"),
        }
    }
}

impl ActionEnum for Action {
    type Game = IslandGame;

    fn as_base_action(&self) -> Option<BaseAction> {
        Some(match self {
            Self::Plan(_) | Self::IslandTrain => return None,
            Self::Train(i) => BaseAction::Train(i32::from(*i)),
            Self::Rest | Self::CampOuting => BaseAction::Sleep,
            Self::Outing => BaseAction::NormalOuting,
            Self::TuckerOuting => BaseAction::FriendOuting,
            Self::Clinic => BaseAction::Clinic,
            Self::Race | Self::TargetRace | Self::FinalRace => BaseAction::Race,
        })
    }

    fn apply(&self, game: &mut Self::Game, rng: &mut impl Rng) -> Result<()> {
        if !matches!(self, Self::Plan(_)) {
            game.ensure_action(self)?;
        }
        let day = game.day()?;
        match self {
            Self::Train(_) | Self::IslandTrain => game.roll_training(self, rng),
            Self::Race | Self::TargetRace | Self::FinalRace => game.enter_race(self),
            Self::Rest | Self::Outing | Self::CampOuting => game.queue_recovery(self),
            Self::TuckerOuting => game.tucker_outing(),
            Self::Clinic => {
                game.record_action(day, 0, false)?;
                BaseAction::do_clinic(&mut game.base, rng)
            }
            Self::Plan(plan) => game.choose_plan(plan),
        }
    }
}

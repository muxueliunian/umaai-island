//! 台服在线完整决策根，以及仅用于查看候选的通用行动面板。

mod event;
mod online;
mod panels;
mod state;

pub use super::construction::{CheckPoint, ConstructionInput, LegalUpgrade, PlanEntry, PlanningInput};
pub use super::racing::{GoalInput, HomeInput, RaceInput};
pub(crate) use event::{Effect, Preview};
pub use event::{EventGain, EventInput, EventOutcome, EventSource};
pub use online::{DeckInput, OnlineFrame, OnlineHistory, OnlineRoot};
pub use panels::{ObservedPanel, PanelMismatch};
pub use state::{Bonds, Positions, SkillTip, StateInput, TuckerEffect, TuckerEvent, TuckerInput};

use std::fmt;
use std::sync::Arc;

use anyhow::{Result, ensure};
use umaai::{BaseParams, BaseStatus, FrameNote, FrameOutcome};
use umasim::game::Game;

use super::{IslandGame, Stage, TurnOutcome};
use crate::data::IslandData;

/// 还原阶段的可恢复错误。
#[derive(Debug)]
pub enum RestoreError {
    /// 缺少影响准入或推演的重要事实。
    Incomplete(&'static str),
    /// 当前服别无法装配指定编组。
    Unsupported(anyhow::Error),
    /// 多项观测之间存在矛盾。
    Conflict(anyhow::Error),
}

impl From<anyhow::Error> for RestoreError {
    fn from(error: anyhow::Error) -> Self {
        Self::Conflict(error)
    }
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Incomplete(message) => f.write_str(message),
            Self::Unsupported(error) | Self::Conflict(error) => write!(f, "{error:#}"),
        }
    }
}

impl std::error::Error for RestoreError {}

impl IslandGame {
    /// 从一帧 `thisTurn.json` 还原局面（**模板只还原通用段**）
    ///
    /// `params` 是协议不发、由宿主注入的量（继承额外属性 / 比赛等级表 / 剧本友人）；
    /// `data` 是剧本自持资产。要求宿主已初始化引擎静态数据（`umaai_core::Data::init`）。
    ///
    /// 返回的 `notes` 是引擎的非致命告警（事件数值不完整导致该事件被跳过），
    /// 调用方应记录或上报，不能当作无异常静默丢弃。
    ///
    /// # 真实剧本要补的部分
    ///
    /// - 阶段：按 `status.playing_state` / `source` 投影到自己的阶段机（模板固定 `Train`）；
    /// - 人头：非卡人头（理事长 / 记者 / 剧本角色）的字段与位置；
    /// - 剧本专属状态：检查点、赛程进度、友人段数等。
    pub fn from_frame(
        status: &BaseStatus,
        params: &BaseParams,
        data: Arc<IslandData>,
    ) -> Result<(Self, Vec<FrameNote>)> {
        ensure!(status.scenario_id == crate::SCENARIO_ID, "当前帧不属于无人岛剧本");
        ensure!(
            status.playing_state == 1 && !status.is_after_training,
            "通用帧只接受行动前的主页"
        );
        ensure!(
            status.race_history.iter().all(|&t| (0..status.turn).contains(&t)),
            "比赛历史含无效回合或尚未发生的赛事"
        );
        ensure!(status.locked_training_id == -1, "通用帧不支持锁定训练");
        let FrameOutcome { game: mut base, notes } = status.to_base_game(params)?;
        ensure!(
            !status.is_racing || base.uma.is_race_turn(base.turn),
            "通用帧的必赛标记与离线赛历冲突"
        );
        let mut game = Self {
            card_effects: Self::resolve_deck(&data, &mut base, false, |_| None)?,
            planning: crate::config::PlanningWeights::new(&Default::default(), &base.card_type_count),
            base,
            persons: Vec::new(),
            stage: Stage::Train,
            construction: None,
            home: None,
            races: Default::default(),
            fans: None,
            support_history: Default::default(),
            trainer_effects: Default::default(),
            house: Vec::new(),
            specialty: [0; 5],
            review_levels: 0,
            taiwan_training: false,
            pending_hints: Vec::new(),
            hints: Default::default(),
            learned_skills: Default::default(),
            rules: Default::default(),
            tucker: Default::default(),
            tucker_choices: Default::default(),
            outcome: TurnOutcome::Ready,
            great_reviews: 0,
            source_history: None,
            rollout_fast_plan: false,
            strategy: None,
            data,
        };
        game.init_persons()?;
        Ok((game, notes))
    }
}

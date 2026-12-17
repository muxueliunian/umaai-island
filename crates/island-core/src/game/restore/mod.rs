//! 通用在线示例与无人岛离线只读帧使用不同的解析入口。
//!
//! 在线帧 `thisTurn.json` → 局面。通用段（回合 / 五维 / 体力 / 卡组 / 羁绊 / 状态位）
//! 由引擎 [`BaseStatus::to_base_game`] 负责；**剧本专属还原归剧本**：阶段投影
//! （`playing_state` / `source`）、检查点、友人 / 赛事进度等必须在真实剧本里补。
//! 模板用 [`Stage::Train`] 占位：它只表示「停在训练决策点」，不解释回合状态机。
//!
//! 实机示例只读取通用段。脱敏的先行离线帧走独立只读入口，不送入训练员。

pub mod offline;

use std::sync::Arc;

use anyhow::{Result, ensure};
use umaai::{BaseParams, BaseStatus, FrameNote, FrameOutcome};
use umasim::game::Game;

use super::{IslandGame, Stage};
use crate::data::IslandData;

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
        let FrameOutcome { game: base, notes } = status.to_base_game(params)?;
        ensure!(
            !status.is_racing || base.uma.is_race_turn(base.turn),
            "通用帧的必赛标记与离线赛历冲突"
        );
        let mut game = Self {
            base,
            persons: Vec::new(),
            stage: Stage::Train,
            construction: None,
            home: None,
            races: Default::default(),
            fans: None,
            support_history: Default::default(),
            board_ready: true,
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
            event_progress: Default::default(),
            experiment: None,
            strategy: None,
            data,
        };
        game.init_persons()?;
        Ok((game, notes))
    }
}

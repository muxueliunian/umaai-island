//! 台服决策点的局面还原。行动后待选事件可能早于当日建设结算。

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use umaai::Config;
use umasim::game::{Game, InheritInfo};

use super::{
    CheckPoint, ConstructionInput, HomeInput, PlanningInput, RaceInput, RestoreError, StateInput, TuckerEvent,
    TuckerInput,
};
use crate::game::{TurnOutcome, schedule};
use crate::{IslandConfig, IslandData, IslandGame, PanelInput, Stage};

/// 按编组顺序提供的六张实际卡片和本局继承信息。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeckInput {
    /// 衣装号。
    pub uma_id: u32,
    /// 卡号乘十加突破档。
    pub cards: [u32; 6],
    /// 真实等级，不能省略。
    pub card_levels: [u8; 6],
    /// 五种蓝因子星数合计。
    pub inherit_blue: Option<[u8; 5]>,
    /// 继承额外五维及技能 Pt。
    pub extra_count: Option<[i32; 6]>,
}

/// 单次决策的实局输入。不包含任何训练收益或后续行动。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OnlineFrame {
    /// 编组和继承。
    pub deck: DeckInput,
    /// 行动或规划前角色和人员状态。
    pub state: StateInput,
    /// 当前建设状态。
    pub construction: ConstructionInput,
    /// 仅编入塔克时提供。
    pub tucker: Option<TuckerInput>,
    /// 当日指令、目标分支、可报清单和历史。
    pub home_constraints: HomeInput,
}

/// 已观测的原始历史，和推演中变化的状态分开保留。
#[derive(Debug, Clone, PartialEq)]
pub struct OnlineHistory {
    /// 全部角色状态 ID，包括尚未建模的效果。
    pub chara_effects: Vec<u32>,
    /// 服务器已扣除的技能 Pt，不再作为可用点数入账。
    pub skill_pt_spent: i32,
    /// 已结算的各期评价。
    pub check_points: Vec<CheckPoint>,
    /// 已发生的塔克事件和分支。
    pub tucker_events: Vec<TuckerEvent>,
    /// 各次已结算赛果，保留可选的新增粉丝数。
    pub race_history: Vec<RaceInput>,
}

/// 在线决策根。只读面板复算取自相同的前置条件。
pub struct OnlineRoot {
    pub(crate) game: IslandGame,
    pub(super) panel: Option<PanelInput>,
    /// 行动后的已建设施可匹配多个结算节点，不能续搜。
    pub(crate) settlement_ambiguous: bool,
    /// 不影响当前面板校验的缺省项和推演近似。
    pub warnings: Vec<String>,
}

impl OnlineRoot {
    /// 供候选枚举、预览和搜索共用的局面。
    pub fn game(&self) -> &IslandGame {
        &self.game
    }
}

impl DeckInput {
    /// 返回台服各槽已解锁的 106 型固有对应的友情训练下标。须先初始化引擎数据。
    pub fn friendship_specialties(&self, data: &IslandData) -> Result<[Option<u8>; 6]> {
        let catalog = umaai_core::Data::get()?;
        let mut specialties = [None; 6];
        for (slot, &code) in self.cards.iter().enumerate() {
            let card = catalog.get_card(code / 10)?;
            if card.unique_effect_type == 6
                && data
                    .card_effects(code / 10, code % 10, Some(self.card_levels[slot]), true)?
                    .unlocked
            {
                ensure!((0..5).contains(&card.card_type), "106 型固有缺少擅长训练");
                specialties[slot] = Some(card.card_type.try_into()?);
            }
        }
        Ok(specialties)
    }

    fn build(&self, config: &Config, data: Arc<IslandData>, warnings: &mut Vec<String>) -> Result<IslandGame> {
        let blue_count = self.inherit_blue.unwrap_or_else(|| {
            warnings.push("inherit_blue 未知，按零蓝星推演".into());
            [0; 5]
        });
        let extra_count = self.extra_count.unwrap_or_else(|| {
            warnings.push("extra_count 缺省，使用 ai_config.toml 的继承加值".into());
            config.inherit().extra_count
        });
        ensure!(extra_count.iter().all(|&n| (0..=65535).contains(&n)), "继承加值越界");
        let inherit = InheritInfo {
            blue_count: blue_count.map(i32::from),
            extra_count,
        };
        let mut game = IslandGame::newgame(self.uma_id, &self.cards, inherit, config.race_grades()?, data)?;
        game.use_taiwan_training()?;
        game.set_card_levels(self.card_levels)?;
        Ok(game)
    }
}

impl IslandGame {
    /// 读取实局提供的历史。离线模拟和通用帧没有这份记录。
    pub fn online_history(&self) -> Option<&OnlineHistory> {
        self.source_history.as_deref()
    }
}

impl OnlineFrame {
    /// 按台服实际等级还原稳定节点。传入本期规划条件时还原 Plan，否则还原 Train。
    /// 调用方须先从同一数据根初始化静态数据。此方法不执行 Begin、评价或奖励事件。
    pub fn restore(
        &self,
        planning: Option<&PlanningInput>,
        base: &Config,
        config: &IslandConfig,
        data: Arc<IslandData>,
        seed: u64,
    ) -> Result<OnlineRoot, RestoreError> {
        let stage = if planning.is_some() { Stage::Plan } else { Stage::Train };
        self.restore_at(stage, planning, base, config, data, seed)
    }

    /// 还原待选事件的局面，不依赖事件资料。行动后停在 End，行动前停在 Train。
    pub fn restore_for_event(
        &self,
        after_action: bool,
        base: &Config,
        config: &IslandConfig,
        data: Arc<IslandData>,
        seed: u64,
    ) -> Result<OnlineRoot, RestoreError> {
        let stage = if after_action { Stage::End } else { Stage::Train };
        self.restore_at(stage, None, base, config, data, seed)
    }

    fn restore_at(
        &self,
        stage: Stage,
        planning: Option<&PlanningInput>,
        base: &Config,
        config: &IslandConfig,
        data: Arc<IslandData>,
        seed: u64,
    ) -> Result<OnlineRoot, RestoreError> {
        let mut warnings = Vec::new();
        let day = self.state.turn;
        if self.construction.tickets.is_none() && (4..=72).contains(&day) {
            return Err(RestoreError::Incomplete("缺少岛训券实时库存 tickets"));
        }
        if schedule::camp(day)
            && day < 73
            && self.state.ordinary_levels.is_none()
            && self.state.train_click_counts.is_none()
        {
            return Err(RestoreError::Incomplete("夏合宿缺普通训练等级及成功次数"));
        }
        let mut game = self
            .deck
            .build(base, data, &mut warnings)
            .map_err(RestoreError::Unsupported)?;
        game.configure(config)?;
        game.stage = stage;
        game.base.turn = i32::from(day) - 1;
        game.outcome = if stage.after_action(day) {
            TurnOutcome::Settled
        } else {
            TurnOutcome::Ready
        };
        game.check_online_deck(&self.state, self.tucker.as_ref(), &mut warnings)?;
        let construction = game.construction.as_mut().context("缺少建设状态")?;
        let settlement_ambiguous = if stage == Stage::End {
            construction.restore_after_action(&game.data, day, &self.construction)?
        } else {
            construction.restore(&game.data, day, &self.construction, planning)?;
            false
        };
        if settlement_ambiguous {
            warnings.push("行动后设施未变，无法确认建设节点是否已发券和灵感，仅按基策估值".into());
        }
        for review in &self.construction.check_points {
            if review.result_state == 2 {
                game.great_reviews += 1;
                game.review_levels += u8::from(matches!(review.period, 2 | 4));
            }
        }
        let panel = game.install_state(&self.state, &mut warnings)?;
        game.restore_races(&self.home_constraints, self.state.race_aptitudes, &mut warnings)?;
        if let Some(tucker) = &self.tucker {
            game.install_tucker(tucker, &mut warnings)?;
        }
        game.source_history = Some(Arc::new(OnlineHistory {
            chara_effects: self.state.chara_effects.clone(),
            skill_pt_spent: self.state.skill_pt_spent,
            check_points: self.construction.check_points.clone(),
            tucker_events: self.tucker.as_ref().map_or_else(Vec::new, |t| t.events_seen.clone()),
            race_history: self.home_constraints.race_history.clone(),
        }));
        game.set_rule_master(seed);
        Ok(OnlineRoot {
            game,
            panel: (stage == Stage::Train).then_some(panel),
            settlement_ambiguous,
            warnings,
        })
    }
}

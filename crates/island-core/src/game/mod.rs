//! 剧本局面（`IslandGame`）、资源快照与装配
//!
//! 状态底座复用引擎 [`BaseGame`]（回合 / 马娘 / 卡组 / 继承 / 规则流），剧本只加自己的
//! 阶段机、人头与剧本资产。契约 impl 集中在 [`traits`]，本文件只放 inherent 方法。

pub mod action;
mod commands;
mod construction;
mod events;
mod racing;
pub mod replay;
pub mod restore;
mod rewards;
mod roster;
mod schedule;
pub mod stage;
mod training;
pub mod traits;

#[cfg(test)]
mod resume;

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use umaai::Config;
use umaai_core::rng::StrategyRng;
use umasim::game::base::{BaseGame, BasePerson, RuleStreams};
use umasim::game::{Game, InheritInfo, SupportCard, Trainer};

pub use action::Action;
pub use commands::HomeCommands;
use construction::Construction;
pub use construction::{BuildPlan, ConstructionView};
pub use events::{
    ActionOutcome, EventChoice, EventEffects, EventSource, Experiment, FixedEvent, HintLedger, KnownEvent, KnownEvents,
    RaceComparison, RaceResult, TuckerCheck, TuckerRepeat, TuckerReport,
};
use events::{EventProgress, HintInput};
pub use racing::{Aptitudes, CareerFailure, RaceGoal, RaceProgram, RaceRecord};
use roster::{Participants, Placement};
pub use stage::Stage;
pub use training::TrainingPreview;

use crate::IslandConfig;
use crate::config::EventRules;
pub use crate::config::{LearnedSkills, TuckerChoices};
use crate::data::IslandData;

/// 当前无人岛专属资源的只读快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct IslandView {
    /// 仅含通用字段的帧没有建设状态。
    pub construction: Option<ConstructionView>,
    /// 已发放的提示，按技能组、稀有度、当前等级排列。
    #[serde(default)]
    pub hints: Vec<(u32, u8, u8)>,
    /// 本局已结算的大好评次数。
    #[serde(default)]
    pub great_reviews: u8,
    /// 已核对的粉丝总数。缺少输入时为 None。
    #[serde(default)]
    pub fans: Option<u32>,
}

/// 剧本局面
///
/// 状态底座复用引擎的 [`BaseGame`]（回合 / 马娘 / 卡组 / 继承 / 规则流），剧本只加自己的
/// 阶段机、人头、策略流与剧本资产。
#[derive(Debug, Clone, PartialEq)]
pub struct IslandGame {
    /// 引擎状态底座（经 `Deref` 取用；底座方法名不得与契约方法同名，见 AGENTS.md）
    base: BaseGame,
    /// 人头（模板直接复用引擎参考实现 `BasePerson`；真实剧本可定义自己的 `Person`）
    persons: Vec<BasePerson>,
    /// 剧本自持阶段机
    stage: Stage,
    construction: Option<Construction>,
    home: Option<HomeCommands>,
    races: racing::Races,
    fans: Option<u32>,
    support_history: training::SupportHistory,
    board_ready: bool,
    house: Vec<usize>,
    specialty: [i32; 5],
    review_levels: u8,
    taiwan_training: bool,
    pending_hints: Vec<usize>,
    hints: HintLedger,
    learned_skills: LearnedSkills,
    rules: EventRules,
    tucker: events::Tucker,
    tucker_choices: TuckerChoices,
    event_progress: EventProgress,
    experiment: Option<events::Trial>,
    /// 剧本自持策略流（动作结算与剧本机制随机；从规则主种子派生）
    strategy: Option<StrategyRng>,
    /// 剧本自持资产（宿主载入后注入；训练表等数值都取自它）
    data: Arc<IslandData>,
}

impl Deref for IslandGame {
    type Target = BaseGame;

    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

impl DerefMut for IslandGame {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.base
    }
}

impl IslandGame {
    /// 使用编入塔克的卡组建局。宿主须先调用 `umaai_core::Data::init`。
    ///
    /// `data` 是剧本自持资产（宿主载入后注入）：训练基础值表等数值都取自它。
    pub fn newgame(
        uma_id: u32,
        deck_ids: &[u32],
        inherit: InheritInfo,
        race_grades: &[i32],
        data: Arc<IslandData>,
    ) -> Result<Self> {
        ensure!(deck_ids.len() <= 6, "无人岛支援卡槽超过六个");
        let mut base = BaseGame::new(uma_id, deck_ids, inherit, data.initial_limits(), race_grades)?;
        let (construction, tucker) = Construction::from_deck(&data, &base.deck)?;
        // 通用底座默认选最后一张友人或团体卡。岛上只按塔克的实际卡片登记外出进度。
        base.friend = umasim::game::FriendState::new(Some(tucker))?;
        let mut game = Self {
            base,
            persons: Vec::new(),
            stage: Stage::Begin,
            construction: Some(construction),
            home: None,
            races: Default::default(),
            fans: None,
            support_history: Default::default(),
            board_ready: false,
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
        game.grant_starting_bonds()?;
        Ok(game)
    }

    fn card_unlocked(&self, card: &SupportCard) -> bool {
        !self.taiwan_training
            || 15 + (card.data.rarity + card.rank) * 5 >= u32::from(self.data.passive(card.card_id).tw_unlock)
    }

    /// 登记当前行动前已知的粉丝总数。只接受未执行的行动面板。
    pub fn set_fan_count(&mut self, day: u8, fans: u32) -> Result<()> {
        self.require_observed()?;
        ensure!(
            self.stage == Stage::Train
                && self.day()? == day
                && self.career_failure().is_none()
                && self.progress()?.awaiting_action(day),
            "只能为当前行动前局面提供粉丝数"
        );
        ensure!(
            self.last_race().is_none_or(|record| fans >= record.fans),
            "不能低于最近一次已结算的赛后粉丝数"
        );
        self.fans = Some(fans);
        Ok(())
    }

    /// 加载配置中的概率、塔克选项和已学技能数，不改变已结算事件或已揭示的人员。
    pub fn configure(&mut self, config: &IslandConfig) {
        self.rules = config.events;
        self.set_tucker_choices(config.tucker_choices);
        self.set_learned_skills(config.learned_skills);
    }

    /// 设置后续塔克事件的选项。已完成的段数和既有奖励保持不变。
    pub fn set_tucker_choices(&mut self, choices: TuckerChoices) {
        self.tucker_choices = choices;
    }

    /// 更新用于卡片固有的实际技能计数。未学习的技能提示不计入。
    pub fn set_learned_skills(&mut self, learned: LearnedSkills) {
        self.learned_skills = learned;
    }

    /// 按技能组与稀有度查询局内提示等级。
    pub fn hints(&self) -> &HintLedger {
        &self.hints
    }

    /// 追加一个人头（按当前人数分配人头序号）
    fn add_person(&mut self, mut person: BasePerson) {
        person.person_index = self.persons.len() as i32;
        self.persons.push(person);
    }

    /// 取剧本资源快照（**单一取数口**；何时取由宿主决定）
    #[must_use]
    pub fn view(&self) -> IslandView {
        IslandView {
            construction: self.construction.as_ref().map(Construction::view),
            hints: self.hints.iter().collect(),
            great_reviews: self.event_progress.great_reviews(),
            fans: self.fans,
        }
    }

    fn day(&self) -> Result<u8> {
        ensure!((0..=crate::MAX_TURN).contains(&self.base.turn), "引擎回合越界");
        Ok((self.base.turn + 1) as u8)
    }

    fn progress(&self) -> Result<&Construction> {
        self.construction.as_ref().context("缺少无人岛建设状态，通用帧不能续跑")
    }

    fn progress_mut(&mut self) -> Result<&mut Construction> {
        self.construction.as_mut().context("缺少无人岛建设状态，通用帧不能续跑")
    }

    fn require_observed(&self) -> Result<()> {
        ensure!(self.experiment.is_none(), "实验局不接受实录输入");
        Ok(())
    }

    /// 在行动决策点记入一次已知结算，只推进发展 Pt 与券库存。
    ///
    /// `turn` 使用游戏回合 T1–78。传入本回合含事件的发展 Pt 总增量及是否耗券。
    /// 用于只核对建设的资源回放，不代表已经参赛或通过限期，不能据此领取赛奖与结局。
    /// 结算不选择行动、不改五维和体力。后续阶段仍由引擎按正常次序执行。
    pub fn record_turn(&mut self, turn: u8, development: u16, spent_ticket: bool) -> Result<()> {
        self.require_observed()?;
        self.record_action(turn, development, spent_ticket)
    }

    fn record_action(&mut self, turn: u8, development: u16, spent_ticket: bool) -> Result<()> {
        ensure!(
            self.stage == Stage::Train && turn == self.day()?,
            "当前不是 T{turn} 的行动决策点"
        );
        ensure!(self.career_failure().is_none(), "育成已结束");
        if spent_ticket {
            self.ensure_action(&Action::IslandTrain)?;
        }
        self.progress_mut()?.record(turn, development, spent_ticket)
    }

    fn choose_plan(&mut self, plan: &BuildPlan) -> Result<()> {
        ensure!(self.stage == Stage::Plan, "当前不是建设计划决策点");
        let day = self.day()?;
        let progress = self.construction.as_mut().context("缺少无人岛建设状态")?;
        progress.commit(&self.data, day, plan)
    }

    /// 使用台服固有解锁等级和灵感池。卡片面板按该突破档的最高等级处理。
    pub fn use_taiwan_training(&mut self) -> Result<()> {
        if !self.taiwan_training {
            ensure!(!self.race_entered(), "比赛报名后不能切换服别");
            self.check_region_change()?;
            let mut next = self.clone();
            next.taiwan_training = true;
            next.update_race_filter()?;
            *self = next;
        }
        Ok(())
    }

    fn race_command_enabled(&self) -> bool {
        self.home.as_ref().is_none_or(|home| home.allows(401))
    }

    fn ensure_end_input(&self, day: u8, allow_race: bool) -> Result<()> {
        self.require_observed()?;
        ensure!(
            self.day()? == day && self.stage == Stage::End && !self.event_progress.end_complete(day),
            "当前不是 T{day} 未结算的 End"
        );
        ensure!(allow_race || !self.race_entered(), "比赛回合的粉丝数请随赛果登记");
        Ok(())
    }

    fn built(&self) -> Result<[u16; 6]> {
        Ok(self.progress()?.built())
    }

    fn bonuses(&self) -> Result<Option<crate::data::Bonuses>> {
        Ok(self.progress()?.bonuses())
    }

    fn effective_level(&self, slot: usize) -> usize {
        if self.base.is_xiahesu() || self.base.turn >= 72 {
            5
        } else {
            self.ordinary_level(slot)
        }
    }

    fn ordinary_level(&self, train: usize) -> usize {
        let count = self.base.train_level_count.get(train).copied().unwrap_or(0).max(0);
        (1 + count as usize / 4 + usize::from(self.review_levels)).min(5)
    }

    // 实验建局和引擎入口都从同一主种子派生规则流及策略流。
    fn init_streams(&mut self, master: u64) {
        self.base.init_rule_streams(master);
        self.reset_strategy_stream();
    }

    /// 派生本局面自持的策略流（注入点与回合边界调用）
    pub(crate) fn reset_strategy_stream(&mut self) {
        self.strategy = StrategyRng::for_turn(self.base.master(), self.base.turn as u64);
    }

    /// 按当前回合的实录执行 Begin 或 End。必须提供所有已发生的通用事件，明确没有时传空列表。
    ///
    /// 成功后由宿主调用一次 Game::next。缺项、冲突或结算失败时保留局面及随机流，可修正输入后重试。
    pub fn settle_events(&mut self, day: u8, events: KnownEvents) -> Result<()> {
        self.settle_with_inputs(day, events, None, HintInput::Sample)
    }

    fn settle_with_inputs(
        &mut self,
        day: u8,
        events: KnownEvents,
        placement: Option<&Placement>,
        hints: HintInput<'_>,
    ) -> Result<()> {
        self.require_observed()?;
        ensure!(day == self.day()?, "当前不是 T{day}");
        let ready = match (&events, self.stage) {
            (KnownEvents::Begin { .. }, Stage::Begin) => !self.board_ready,
            (KnownEvents::End { .. }, Stage::End) => !self.event_progress.end_complete(day),
            _ => false,
        };
        ensure!(ready, "T{day} 事件阶段不符或已结算");
        events.check_groups()?;
        self.event_transaction(day, Some(events), placement, hints)
    }

    fn run_event_stage(&mut self, day: u8) -> Result<()> {
        // 宿主可重复调用已完成的阶段。显式实录的重复提交仍由 settle_with_inputs 拒绝。
        if self.stage == Stage::End && self.event_progress.end_complete(day) {
            return Ok(());
        }
        self.event_transaction(day, None, None, HintInput::Sample)
    }

    fn event_transaction(
        &mut self,
        day: u8,
        batch: Option<KnownEvents>,
        placement: Option<&Placement>,
        mut hints: HintInput<'_>,
    ) -> Result<()> {
        // 同一阶段可能先发奖励再抽灵感。全部成功才连同随机流一起提交，失败可从原局重试。
        let mut next = self.clone();
        let mut streams = next.base.take_rule_streams()?;
        match self.stage {
            Stage::Begin => next.begin_events(day, batch, &mut streams, placement, &mut hints)?,
            Stage::End => {
                next.end_events(day, batch, &mut streams.event, &mut hints)?;
                next.event_progress.complete_end(day)?;
            }
            Stage::Review => {
                let (period, result) = next.review_events(&mut streams.event, &mut hints)?;
                next.review_roster(period, result)?;
            }
            _ => anyhow::bail!("当前阶段不处理事件"),
        }
        hints.finish()?;
        next.base.put_rule_streams(streams);
        *self = next;
        Ok(())
    }

    fn begin_events(
        &mut self,
        day: u8,
        batch: Option<KnownEvents>,
        streams: &mut RuleStreams,
        placement: Option<&Placement>,
        hints: &mut HintInput<'_>,
    ) -> Result<()> {
        if self.board_ready {
            return Ok(());
        }
        self.begin_stories(day, batch, &mut streams.event, hints)?;
        self.prepare_panel(&mut streams.turn_fixed, placement)?;
        self.board_ready = true;
        Ok(())
    }

    fn checkpoint(&mut self, day: u8) -> Result<()> {
        let progress = self.construction.as_mut().context("缺少无人岛建设状态")?;
        progress.checkpoint(&self.data, day)
    }

    /// 主循环与搜索分支共用同一套阶段结算。
    pub(crate) fn stage_body<T: Trainer<Self>>(
        &mut self,
        trainer: &T,
        decision: &mut StdRng,
        strategy: &mut StrategyRng,
    ) -> Result<()> {
        let day = self.day()?;
        match self.stage {
            Stage::Begin | Stage::End | Stage::Review => self.run_event_stage(day),
            Stage::Plan | Stage::Train => {
                if self.experiment.is_some() && self.stage == Stage::Train && !self.has_enough_fans()? {
                    return self.record_missed_target(day);
                }
                let actions = self.list_actions()?;
                let selection = trainer.select_action(self, &actions, decision)?;
                let action = actions.get(selection).context("训练员返回的动作下标越界")?;
                self.apply_action(action, strategy)
            }
            Stage::CheckPoint => self.checkpoint(day),
        }
    }
}

/// 从引擎配置与剧本资产装配一局剧本局面（终端样例外壳与剧本侧测试共用）
///
/// 数据根与配置由宿主注入：本函数只读宿主给的 [`Config`] 与 [`IslandData`]，不碰任何路径。
pub fn build_game(cfg: &Config, data: Arc<IslandData>) -> Result<IslandGame> {
    IslandGame::newgame(cfg.sim.uma, &cfg.sim.cards, cfg.inherit(), cfg.race_grades()?, data)
}

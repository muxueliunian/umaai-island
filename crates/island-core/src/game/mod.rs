//! 剧本局面（`IslandGame`）、资源快照与装配
//!
//! 状态底座复用引擎 [`BaseGame`]（回合 / 马娘 / 卡组 / 继承 / 规则流），剧本只加自己的
//! 阶段机、人头与剧本资产。游戏契约集中在 [`traits`]，搜索适配由搜索模块负责。

pub mod action;
mod bounded;
mod commands;
mod construction;
mod events;
mod racing;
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
use umasim::game::{Game, InheritInfo, Trainer};

pub use action::Action;
pub use commands::HomeCommands;
pub(crate) use commands::{Admission, TicketEffect};
use construction::Construction;
pub(crate) use construction::PlanPreview;
pub use construction::{BuildPlan, ConstructionView};
pub use events::HintLedger;
use events::TurnOutcome;
#[cfg(test)]
pub(crate) use racing::test_race_panel;
pub use racing::{Aptitudes, CareerFailure, RaceGoal, RaceProgram, RaceRecord};
pub(crate) use rewards::apply_layer;
use roster::Participants;
pub use stage::{Stage, StageOperation};
pub use training::{PanelContext, PanelInput, PanelSeat, TrainingPreview};
pub(crate) use training::{Training, TrainingFailure};

use crate::IslandConfig;
use crate::config::{EventRules, PlanningWeights};
pub use crate::config::{LearnedSkills, TuckerChoices};
use crate::data::{CardEffects, Facilities, IslandData, PlanWindow};

/// 当前建设窗口和估值资源的值快照，不复制计划与灵感账本。
#[derive(Clone, Copy)]
pub(crate) struct EvalState {
    /// 本期规划窗口，末期评价后或缺失剧本状态时为空。
    pub(crate) window: Option<PlanWindow>,
    /// 速、耐、力、根、智、海之家的完整状态编号。
    pub(crate) facilities: [u16; 6],
    /// 本期累计发展 Pt。
    pub(crate) points: u32,
    /// 已实际结算的最高建设节点。
    pub(crate) settled: u16,
    /// 当前岛训券库存。
    pub(crate) tickets: u8,
    /// 已知的累计粉丝数。
    pub(crate) fans: Option<u32>,
}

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
    /// 累计粉丝数。通用帧未提供时为 None。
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
    // 卡组顺序与底座一致。仅在建局、设置实级和切服时解析，推演分支共享。
    card_effects: Arc<[CardEffects]>,
    support_history: training::SupportHistory,
    trainer_effects: rewards::TrainerEffects,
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
    outcome: TurnOutcome,
    great_reviews: u8,
    // 仅保留实局提供的历史事实，所有模拟分支只读共享。
    source_history: Option<Arc<restore::OnlineHistory>>,
    planning: PlanningWeights,
    /// 仅搜索分支的后续规划使用快速单候选。
    rollout_fast_plan: bool,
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
    /// 按日服规则建局。宿主须先调用 `umaai_core::Data::init`。
    ///
    /// `race_grades` 须至少 72 项且各项为 0–4。只取前 72 项限制自选赛，0 禁赛，
    /// 1–4 为 G1 至公开赛。适性更新保留原上限。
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
        base.friend = umasim::game::FriendState::new(tucker)?;
        let races = racing::Races::new_career(base.race_grades.clone())?;
        let mut game = Self {
            card_effects: Self::resolve_deck(&data, &mut base, false, |_| None)?,
            planning: PlanningWeights::new(&Default::default(), &base.card_type_count),
            base,
            persons: Vec::new(),
            stage: Stage::Begin,
            construction: Some(construction),
            home: None,
            races,
            fans: Some(0),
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
            outcome: TurnOutcome::Pending,
            great_reviews: 0,
            source_history: None,
            rollout_fast_plan: false,
            strategy: None,
            data,
        };
        game.update_race_filter()?;
        game.init_persons()?;
        game.adjust_starting_bonds(0)?;
        Ok(game)
    }

    fn resolve_deck(
        data: &IslandData,
        base: &mut BaseGame,
        taiwan: bool,
        level: impl Fn(usize) -> Option<u8>,
    ) -> Result<Arc<[CardEffects]>> {
        let mut effects = Vec::with_capacity(base.deck.len());
        let mut race_bonus = 0;
        for (slot, card) in base.deck.iter().enumerate() {
            let effect = data.card_effects(card.card_id, card.rank, level(slot), taiwan)?;
            if taiwan && base.friend.card_id == Some(card.card_id) {
                base.friend.vital_bonus = effect.regular.event_recovery_amount_up;
                base.friend.event_bonus = effect.regular.event_effect_up;
            }
            race_bonus += effect.regular.saihou + effect.permanent.saihou;
            effects.push(effect);
        }
        base.uma.race_bonus = race_bonus;
        Ok(effects.into())
    }

    fn card_unlocked(&self, slot: usize) -> bool {
        self.card_effects.get(slot).is_some_and(|effect| effect.unlocked)
    }

    fn deck_fan_bonus(&self) -> u32 {
        self.card_effects.iter().map(|effect| effect.fan_bonus).sum()
    }

    /// 逐槽设置六张支援卡的实际等级，默认取各卡当前突破档满级。
    ///
    /// 实际等级决定训练词条、卡组固有的解锁门槛、赛后加成与粉丝加成。
    /// 通用开局属性、出现概率及建设预算仍按突破档确定。更换卡组须重新建局，请勿直接替换底座卡槽。
    ///
    /// 卡组不足六张、已报名比赛或等级不在 1 至当前突破档上限之间时返回错误，局面不变。
    /// 设置等级不追溯已经结算的行动。
    pub fn set_card_levels(&mut self, levels: [u8; 6]) -> Result<()> {
        ensure!(self.base.deck.len() == levels.len(), "设置实际等级须有六张支援卡");
        ensure!(!self.race_entered(), "比赛报名后不能调整支援卡等级");
        let mut next = self.clone();
        next.refresh_deck(|slot| levels.get(slot).copied())?;
        *self = next;
        Ok(())
    }

    fn refresh_deck(&mut self, level: impl Fn(usize) -> Option<u8>) -> Result<()> {
        let opening = self.base.turn == 0 && self.stage == Stage::Begin && self.construction.is_some();
        let previous = if opening { self.starting_bonds()? } else { 0 };
        self.card_effects = Self::resolve_deck(&self.data, &mut self.base, self.taiwan_training, level)?;
        if opening {
            self.adjust_starting_bonds(previous)?;
        }
        Ok(())
    }

    /// 登记当前行动前已知的粉丝总数。只接受未执行的行动面板。
    pub fn set_fan_count(&mut self, day: u8, fans: u32) -> Result<()> {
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

    /// 加载策略和事件配置，并同步更新离线局的自选赛档位和限期。配置无效时局面不变。
    pub fn configure(&mut self, config: &IslandConfig) -> Result<()> {
        config.validate()?;
        ensure!(!self.race_entered(), "比赛报名后不能修改配置");
        self.configure_race_filter(config.min_race_aptitude)?;
        self.planning = PlanningWeights::new(&config.trainer, &self.base.card_type_count);
        self.rules = config.events;
        self.set_tucker_choices(config.tucker_choices);
        self.set_learned_skills(config.learned_skills);
        Ok(())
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

    // 训练站位、事件候选和 Game 契约共用出现时点，离场友人不能再出现。
    fn available_today(&self, index: usize) -> bool {
        use umasim::game::{FriendOutState, PersonType};
        match self.persons.get(index).map(|p| p.person_type) {
            Some(PersonType::ScenarioCard) => self.base.turn >= 2 && self.friend.out_state != FriendOutState::Away,
            Some(PersonType::Reporter) => self.base.turn >= 13,
            Some(_) => true,
            None => false,
        }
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
            great_reviews: self.great_reviews,
            fans: self.fans,
        }
    }

    fn day(&self) -> Result<u8> {
        ensure!((0..=crate::MAX_TURN).contains(&self.base.turn), "引擎回合越界");
        Ok((self.base.turn + 1) as u8)
    }

    /// 返回只读估值快照。只有通用帧时没有建设窗口，设施按未建设、资源按零处理。
    pub(crate) fn eval_state(&self) -> EvalState {
        let state = self.construction.as_ref();
        let resources = state.map(Construction::resources).unwrap_or_default();
        EvalState {
            window: state.and_then(Construction::window),
            facilities: state.map_or(Facilities::INITIAL, Construction::built),
            points: resources.points,
            settled: resources.settled,
            tickets: resources.tickets,
            fans: self.fans,
        }
    }

    /// 只读预览当前规划阶段一份合法计划的两个建设节点和剩余预算。
    pub(crate) fn plan_preview(&self, plan: &BuildPlan) -> Result<PlanPreview> {
        ensure!(self.stage == Stage::Plan, "当前不是建设计划决策点");
        self.progress()?.preview(&self.data, self.day()?, plan)
    }

    /// 按本期评价规则预览指定累计发展 Pt 的溢出回复量，尚未按当前体力截断。
    pub(crate) fn review_recovery(&self, points: u32) -> Result<u16> {
        Ok(self.progress()?.assessment(&self.data, points)?.recovery)
    }

    /// 校验当前规划阶段的有序计划，返回两个节点建成状态相同且字典序最小的候选。
    pub fn representative_plan(&self, plan: &BuildPlan) -> Result<BuildPlan> {
        ensure!(self.stage == Stage::Plan, "当前不是建设计划决策点");
        self.progress()?.representative(&self.data, self.day()?, plan)
    }

    fn progress(&self) -> Result<&Construction> {
        self.construction.as_ref().context("缺少无人岛建设状态，通用帧不能续跑")
    }

    fn progress_mut(&mut self) -> Result<&mut Construction> {
        self.construction.as_mut().context("缺少无人岛建设状态，通用帧不能续跑")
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

    /// 保留支援卡等级，切换至台服词条、固有、灵感池和赛历。台服缺少卡片时返回错误，局面不变。
    pub fn use_taiwan_training(&mut self) -> Result<()> {
        if !self.taiwan_training {
            ensure!(!self.race_entered(), "比赛报名后不能切换服别");
            self.check_region_change()?;
            let mut next = self.clone();
            next.taiwan_training = true;
            next.refresh_deck(|slot| self.card_effects.get(slot).map(|effect| effect.level))?;
            next.update_race_filter()?;
            *self = next;
        }
        Ok(())
    }

    fn race_command_enabled(&self) -> bool {
        self.home.as_ref().is_none_or(|home| home.allows(401))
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

    // 引擎与剧本从同一主种子派生规则流及策略流。
    fn init_streams(&mut self, master: u64) {
        self.base.init_rule_streams(master);
        self.reset_strategy_stream();
    }

    /// 派生本局面自持的策略流（注入点与回合边界调用）
    pub(crate) fn reset_strategy_stream(&mut self) {
        self.strategy = StrategyRng::for_turn(self.base.master(), self.base.turn as u64);
    }

    /// 在当前决策点执行给定动作，成功后保存策略流的位置。
    pub(crate) fn apply_decision(&mut self, action: &Action) -> Result<()> {
        let mut strategy = self.strategy.context("策略流缺失：应先调用 set_rule_master")?;
        self.apply_action(action, &mut strategy)?;
        self.strategy = Some(strategy);
        Ok(())
    }

    /// 克隆搜索分支，仅后续规划阶段改为直接构造一份计划。
    pub(crate) fn rollout_branch(&self, rollout_seed: u64) -> Self {
        // 同种子续跑保留已揭示面板消耗的固定流位置。新种子只影响后续未揭示结果。
        let mut game = self.clone();
        game.rollout_fast_plan = true;
        if game.rule_master() != Some(rollout_seed) {
            game.set_rule_master(rollout_seed);
        }
        game
    }

    fn checkpoint(&mut self, day: u8) -> Result<()> {
        let progress = self.construction.as_mut().context("缺少无人岛建设状态")?;
        progress.checkpoint(&self.data, day)
    }

    // 阶段内引擎回调需要可变访问整个局面，即使回调报错也要归还已消费的规则流。
    fn with_rule_streams(&mut self, run: impl FnOnce(&mut Self, &mut RuleStreams) -> Result<()>) -> Result<()> {
        let mut streams = self.base.take_rule_streams()?;
        let result = run(self, &mut streams);
        self.base.put_rule_streams(streams);
        result
    }

    /// 主循环与搜索分支共用同一套阶段结算。
    fn stage_body<T: Trainer<Self>>(
        &mut self,
        trainer: &T,
        decision: &mut StdRng,
        observer: &mut impl stage::Observer,
    ) -> Result<()> {
        ensure!(self.strategy.is_some(), "策略流缺失：应先调用 set_rule_master");
        let day = self.day()?;
        match self.stage {
            Stage::Begin if self.outcome == TurnOutcome::Pending => self.with_rule_streams(|game, streams| {
                game.before_panel(day, &mut streams.event)?;
                game.prepare_roster(&mut streams.turn_fixed)?;
                for event in game.generate_events(&mut streams.event) {
                    observer.observe(StageOperation::Event, || {
                        game.run_event(&event, trainer, decision, &mut streams.event)
                    })?;
                }
                game.outcome = TurnOutcome::Ready;
                Ok(())
            }),
            Stage::End if self.outcome != TurnOutcome::Settled => self.with_rule_streams(|game, streams| {
                game.end_events(day, &mut streams.event)?;
                for event in std::mem::take(&mut game.base.unresolved_events) {
                    observer.observe(StageOperation::Event, || {
                        game.run_event(&event, trainer, decision, &mut streams.event)
                    })?;
                }
                game.outcome = TurnOutcome::Settled;
                Ok(())
            }),
            Stage::Begin | Stage::End => Ok(()),
            Stage::Review => self.with_rule_streams(|game, streams| {
                let assessment = game.review_events(&mut streams.event)?;
                game.review_roster(assessment.period, assessment.result)
            }),
            Stage::Plan | Stage::Train => {
                if self.stage == Stage::Train
                    && self.construction.is_some()
                    && self.target_today(day)?
                    && (!self.race_command_enabled() || !self.has_enough_fans()?)
                {
                    return self.record_missed_target(day);
                }
                let candidates = observer.observe(StageOperation::ListActions, || self.decision_actions())?;
                let actions = candidates.as_slice();
                let selection = observer.observe(StageOperation::SelectAction, || {
                    trainer.select_action(self, actions, decision)
                })?;
                let action = actions.get(selection).context("训练员返回的动作下标越界")?;
                observer.observe(StageOperation::ApplyDecision, || self.apply_decision(action))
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

#[cfg(test)]
pub(crate) fn test_game() -> Result<IslandGame> {
    let dir = crate::testing::data_dir();
    umaai_core::Data::init(&dir)?;
    let mut cfg = Config::load_from_data_root(&dir, None)?;
    cfg.sim.uma = 102902;
    cfg.sim.cards = vec![302604, 300624, 302634, 300194, 300440, 302574];
    let mut game = build_game(&cfg, IslandData::load(&dir)?.into())?;
    game.set_rule_master(cfg.sim.seed);
    Ok(game)
}

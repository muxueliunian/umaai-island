//! 台服六卡实录连续验算。仅支持已知结果、无分身、无中途学习技能的完整育成。
//! 入口只接受脱敏的结构化数据，原始协议解析留给导出器。

mod state;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use umaai::Config;
use umasim::game::{FriendOutState, Game, InheritInfo};

use crate::IslandData;
use crate::game::events::{HintDraw, HintInput};
use crate::game::{
    Action, Aptitudes, BuildPlan, HomeCommands, IslandGame, KnownEvents, Placement, Stage, TuckerRepeat,
};
use state::{Panel, Snapshot, compare};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    uma: u32,
    cards: [u32; 6],
    initial: Snapshot,
    turns: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    day: u8,
    begin: KnownEvents,
    begin_hint: Option<HintDraw>,
    unlock: Option<bool>,
    unlock_choice: Option<u8>,
    plan: Option<BuildPlan>,
    panel: Panel,
    command: u16,
    training: Option<TrainingReceipt>,
    training_hints: Vec<HintDraw>,
    third_choice: Option<u8>,
    gain_development: Option<bool>,
    repeat: Option<TuckerRepeat>,
    end_hint: Option<HintDraw>,
    end: KnownEvents,
    after: Snapshot,
    points: u32,
    review: Option<Review>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrainingReceipt {
    success: bool,
    result: Snapshot,
    points: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    period: u8,
    grade: u8,
    hint: HintDraw,
    result: Snapshot,
    points: u32,
}

/// 已逐阶段核对的前缀。截到第 N 回合时包含该回合末的评价及续期计划。
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ReplayReport {
    /// 最后核对的游戏回合，从 1 开始。
    pub through: u8,
    /// 已结算的实际训练次数，含合宿及岛训练。
    pub trainings: u8,
    /// 其中使用岛训券的次数。
    pub island_trainings: u8,
    /// 已收到完整结果的比赛场数。
    pub races: usize,
    /// 已提交的建设计划数。
    pub plans: u8,
    /// 已完成的评价会次数。
    pub reviews: u8,
    /// 按速、耐、力、根、智排列的游戏显示值。
    pub stats: [i32; 5],
    /// 最后核对的技能 Pt。
    pub skill_pt: i32,
    /// 各技能组和稀有度的有效灵感等级之和。
    pub hint_levels: i32,
    /// 最后已知的粉丝总数。
    pub fans: u32,
}

impl IslandGame {
    fn replay_begin(&mut self, turn: &Turn) -> Result<()> {
        let day = turn.day;
        compare("回合", self.day()?, day)?;
        compare("阶段", self.stage, Stage::Begin)?;
        let pending = self.friend.out_state == FriendOutState::BeforeUnlock;
        ensure!(pending == turn.unlock.is_some(), "缺少或多报塔克解锁判定");
        if let Some(hit) = turn.unlock {
            self.set_observed_tucker_unlock(day, hit)?;
        }
        ensure!(
            (turn.unlock == Some(true)) == turn.unlock_choice.is_some(),
            "塔克解锁选项与判定冲突"
        );
        if let Some(choice) = turn.unlock_choice {
            ensure!((1..=2).contains(&choice), "塔克解锁选项越界");
            self.tucker_choices.recover_on_unlock = choice == 1;
        }
        let hints = HintInput::Recorded {
            support: turn.begin_hint,
            training: &[],
        };
        self.settle_with_inputs(day, turn.begin.clone(), Some(&turn.panel.placement), hints)?;
        let report = self.tucker_report().unlock;
        compare(
            "解锁判定",
            report.map(|c| (c.observed, c.outcome)),
            turn.unlock.map(|hit| (true, hit)),
        )
    }

    fn record_outing(&mut self, action: &Action, turn: &Turn) -> Result<()> {
        let outing = *action == Action::TuckerOuting;
        let step = self.friend.out_used.iter().take_while(|&&v| v).count();
        ensure!(
            (outing && step == 2) == turn.third_choice.is_some(),
            "塔克第三段外出选项不符"
        );
        if let Some(choice) = turn.third_choice {
            ensure!((1..=2).contains(&choice), "塔克第三段外出选项越界");
            self.tucker_choices.recover_on_third = choice == 1;
        }
        ensure!(
            (outing && (8..=60).contains(&turn.day)) == turn.gain_development.is_some(),
            "塔克外出追加事件选项不符"
        );
        if let Some(gain) = turn.gain_development {
            *self
                .tucker_choices
                .gain_development
                .get_mut(step)
                .context("外出段数越界")? = gain;
        }
        Ok(())
    }

    fn replay_end(&mut self, turn: &Turn) -> Result<()> {
        ensure!(
            self.awaits_tucker_repeat() == turn.repeat.is_some(),
            "缺少或多报塔克重复事件判定"
        );
        if let Some(outcome) = turn.repeat {
            self.set_observed_tucker_repeat(turn.day, outcome)?;
        }
        let hints = HintInput::Recorded {
            support: turn.end_hint,
            training: &turn.training_hints,
        };
        self.settle_with_inputs(turn.day, turn.end.clone(), None, hints)?;
        let report = self.tucker_report().repeat;
        compare(
            "塔克重复事件",
            report.map(|c| (c.observed, c.outcome)),
            turn.repeat.map(|hit| (true, hit)),
        )?;
        if let Some(reason) = self.career_failure() {
            bail!("完整实录中途育成失败 {reason:?}");
        }
        self.verify_snapshot(&turn.after)?;
        compare("发展 Pt", self.progress()?.view().points, turn.points)
    }

    fn verify_terminal(&mut self, day: u8) -> Result<()> {
        ensure!(!self.next() && self.event_progress.end_complete(day), "终局未完成");
        Ok(())
    }
}

struct Session {
    game: IslandGame,
    rng: StdRng,
    trainings: u8,
    island_trainings: u8,
    plans: u8,
    reviews: u8,
}

impl Session {
    fn start(mut game: IslandGame, initial: Snapshot, seed: u64) -> Result<Self> {
        game.use_taiwan_training()?;
        game.set_rule_master(seed);
        game.open_recording(&initial)?;
        Ok(Self {
            game,
            rng: StdRng::seed_from_u64(seed),
            trainings: 0,
            island_trainings: 0,
            plans: 0,
            reviews: 0,
        })
    }

    fn advance(&mut self, expected: Stage) -> Result<()> {
        ensure!(self.game.next(), "尚未到达 {expected:?} 就已停止");
        compare("阶段", self.game.stage, expected)
    }

    fn plan(&mut self, targets: Option<BuildPlan>) -> Result<()> {
        self.advance(Stage::Plan)?;
        let plan = targets.context("缺少有序建设计划")?;
        self.game.apply_action(&Action::Plan(plan), &mut self.rng)?;
        self.plans += 1;
        Ok(())
    }

    fn act(&mut self, turn: &Turn) -> Result<()> {
        self.advance(Stage::Train)?;
        let game = &mut self.game;
        game.verify_panel(&turn.panel)?;
        game.set_home_commands(turn.day, HomeCommands::new(&turn.panel.enabled, &[], None))?;
        let mut selected = None;
        for candidate in game.list_actions()? {
            if candidate.command_id(turn.day)? == Some(turn.command) {
                ensure!(selected.is_none(), "指令 {} 对应多个动作", turn.command);
                selected = Some(candidate);
            }
        }
        let action = selected.with_context(|| format!("行动 {} 不在合法候选中", turn.command))?;
        game.record_outing(&action, turn)?;
        if matches!(action, Action::Train(_) | Action::IslandTrain) {
            let receipt = turn.training.as_ref().context("缺少训练成败或直接实结")?;
            let slots: Vec<_> = turn.training_hints.iter().map(|draw| draw.slot).collect();
            game.settle_recorded_training(&action, receipt.success, &slots, &mut self.rng)?;
            game.verify_snapshot(&receipt.result).context("训练直接实结")?;
            compare("训练后发展 Pt", game.progress()?.view().points, receipt.points)?;
            self.trainings += 1;
            self.island_trainings += u8::from(action == Action::IslandTrain);
        } else {
            ensure!(
                turn.training.is_none() && turn.training_hints.is_empty(),
                "未训练却提交了训练记录"
            );
            ensure!(
                !matches!(action, Action::Race | Action::Clinic),
                "缺少自选报名或治疗实录输入"
            );
            game.apply_action(&action, &mut self.rng)?;
        }
        Ok(())
    }

    fn review(&mut self, day: u8, review: Review) -> Result<()> {
        self.advance(Stage::CheckPoint)?;
        self.game.checkpoint(day)?;
        self.advance(Stage::Review)?;
        let hints = HintInput::Recorded {
            support: Some(review.hint),
            training: &[],
        };
        self.game.event_transaction(day, None, None, hints)?;
        let state = self.game.progress()?.view();
        compare("评价", state.last_result, Some((review.period, review.grade)))?;
        compare("评价后发展 Pt", state.points, review.points)?;
        self.game.verify_snapshot(&review.result)?;
        self.reviews += 1;
        Ok(())
    }

    fn run(&mut self, mut turn: Turn) -> Result<()> {
        let day = turn.day;
        self.game.replay_begin(&turn).context("Begin")?;
        if self.game.following_stage() == Some(Stage::Plan) {
            self.plan(turn.plan.take()).context("Plan")?;
        }
        self.act(&turn).context("Train")?;
        self.advance(Stage::End)?;
        self.game.replay_end(&turn).context("End")?;
        if self.game.following_stage() == Some(Stage::CheckPoint) {
            let review = turn.review.take().context("缺少评价实录")?;
            self.review(day, review).context("Review")?;
        }
        ensure!(turn.review.is_none(), "当前没有评价会");
        if self.game.following_stage() == Some(Stage::Plan) {
            self.plan(turn.plan.take()).context("Plan")?;
        }
        ensure!(turn.plan.is_none(), "当前没有建设窗口");
        if day == 78 {
            self.game.verify_terminal(day)?;
        } else {
            self.advance(Stage::Begin)?;
        }
        Ok(())
    }

    fn report(&self, through: u8) -> Result<ReplayReport> {
        let uma = self.game.uma();
        Ok(ReplayReport {
            through,
            trainings: self.trainings,
            island_trainings: self.island_trainings,
            races: self.game.race_history().len(),
            plans: self.plans,
            reviews: self.reviews,
            stats: uma.five_status.map(crate::game::training::displayed),
            skill_pt: uma.skill_pt,
            hint_levels: uma.total_hints,
            fans: self.game.view().fans.context("回放结束缺少粉丝数")?,
        })
    }
}

/// 从开局连续核对台服六卡的脱敏 JSON，返回首个分歧所在回合与阶段。
///
/// `through` 为 1–78，只要求本次核对的前缀完整。完整回放不接受额外回合。
/// 支持固定赛、URA、已知训练结果、休息及塔克外出。当前不接受分身或中途学技能。
/// 调用前由宿主初始化引擎静态表。只从配置读取赛历和种子，不调用训练员或搜索。
pub fn verify_recording(bytes: &[u8], through: u8, config: &Config, data: Arc<IslandData>) -> Result<ReplayReport> {
    ensure!((1..=78).contains(&through), "回放终点应在 T1–T78");
    let record: Recording = serde_json::from_slice(bytes).context("回放格式无效")?;
    ensure!(record.turns.len() <= 78, "完整实录超过 78 回合");
    let game = IslandGame::newgame(
        record.uma,
        &record.cards,
        InheritInfo::default(),
        config.race_grades()?,
        data,
    )?;
    let mut session = Session::start(game, record.initial, config.sim.seed).context("开局")?;
    let mut turns = record.turns.into_iter();
    for day in 1..=through {
        let raw = turns.next().with_context(|| format!("T{day} 缺少整回合记录"))?;
        let turn = serde_json::from_value(raw).with_context(|| format!("T{day} 记录格式无效"))?;
        session.run(turn).with_context(|| format!("T{day}"))?;
    }
    session.report(through)
}

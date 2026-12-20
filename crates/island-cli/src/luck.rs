//! 只在下一份有效搜索决策到达时，按玩家实际提交的行动或建设计划结算运气。
//! 事件、强制单选与已经过期的搜索结果不会提交样本，也不改变推荐。

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use island_core::game::restore::PlanEntry;
use island_core::game::stage::DecisionPoint;
use island_core::search::{IslandTerminalStats, PairedReview, PairedScores};
use island_core::{Action, BuildPlan, IslandGame, MAX_TURN};
use serde::Deserialize;
use serde_json::{Value, json};
use umasim::game::Game;
use umasim::luck::{ActualChoiceInput, DecisionInput, DecisionSurface, LuckTracker, P90Config};
use umasim::search::SearchOutput;

#[cfg(test)]
pub(crate) mod tests;

fn rounded_z(z: f64) -> f64 {
    (z * 1000.0).round() / 1000.0 + 0.0
}

#[derive(PartialEq)]
enum Choice {
    Command(u16, Option<u32>),
    Plan(BuildPlan),
}

impl Choice {
    fn candidate(game: &IslandGame, action: &Action, day: u8) -> Result<Self> {
        if let Action::Plan(plan) = action {
            return Ok(Self::Plan(*plan));
        }
        let id = action.command_id(day)?.context("缺少行动编号")?;
        let race = (id == 401).then(|| game.online_race_program(action)).transpose()?;
        Ok(Self::Command(id, race))
    }

    fn command(pioneer: &Value, day: u8) -> Option<Self> {
        let mut rows = pioneer["history"]["actions"]
            .as_array()?
            .iter()
            .filter(|a| a["turn"] == day);
        let row = rows.next()?;
        if rows.next().is_some() {
            return None;
        }
        let id = u16::deserialize(&row["command_id"]).ok()?;
        let program = Option::<u32>::deserialize(&row["program_id"]).ok()?;
        Some(Self::Command(id, program))
    }

    fn plan(pioneer: &Value, period: u8, review: &PairedReview) -> Option<Self> {
        // 本期提交后，服务器按优先级保留完整的计划。不能拿下一期的表反推本期。
        let island = &pioneer["pioneer_data_set"];
        if island["check_point_info_array"].as_array()?.len() + 1 != usize::from(period) {
            return None;
        }
        let plan = Vec::<PlanEntry>::deserialize(&island["planning_info_array"]).ok()?;
        let rows: Vec<_> = plan.iter().map(|e| (e.priority, e.target_state_id)).collect();
        let submitted = BuildPlan::from_priorities(&rows).ok()?;
        review.representative_plan(&submitted).ok().map(Self::Plan)
    }
}

/// 一次精搜及其独立复评。只保存上一次决策时可见的候选与局面。
pub(crate) struct Observation {
    position: DecisionPoint,
    candidates: Vec<(Choice, f64)>,
    chosen: usize,
    stdev: f64,
    failed: f64,
    hand: Choice,
    review: PairedReview,
}

impl Observation {
    pub(crate) fn new(
        game: &IslandGame,
        actions: &[Action],
        output: &SearchOutput<usize, IslandTerminalStats>,
        hand_index: usize,
        review: PairedReview,
    ) -> Result<Self> {
        let hand = actions.get(hand_index).context("基策候选下标越界")?;
        let position = DecisionPoint::new(game.turn(), matches!(hand, Action::Plan(_))).context("决策时点无效")?;
        let day = position.day();
        ensure!(
            output.actions.len() == output.terminal_results.len(),
            "精搜候选与终局统计数量不符"
        );
        let mut candidates = Vec::with_capacity(output.actions.len());
        for (&index, stats) in output.actions.iter().zip(&output.terminal_results) {
            let action = actions.get(index).context("运气候选下标越界")?;
            let score = stats.official_score.mean();
            ensure!(
                score.is_finite() && stats.official_score.count() > 0,
                "缺少终局官方评分"
            );
            candidates.push((Choice::candidate(game, action, day)?, score));
        }
        let chosen = output.best_action_idx;
        let selected = output.terminal_results.get(chosen).context("缺少中选候选统计")?;
        Ok(Self {
            position,
            candidates,
            chosen,
            stdev: selected.official_score.stdev(),
            failed: selected.career_failed.mean(),
            hand: Choice::candidate(game, hand, day)?,
            review,
        })
    }

    // 两个观测之间只能跳过已证实的强制赛。自选赛也使用 401，必须核对实际目标赛果。
    fn follows(&self, prior: &Self, pioneer: &Value, forced: &BTreeMap<u8, u32>) -> bool {
        let Some(mut days) = prior.position.intervening_actions(self.position) else {
            return false;
        };
        days.all(|day| {
            matches!(Choice::command(pioneer, day), Some(Choice::Command(401, Some(id)))
                if self.review.confirms_forced_race(day, id, forced.get(&day).copied()))
        })
    }

    // 复用结算必须同时核对复评条件和当前帧确认的实选。
    fn repeats(&self, pending: &Pending, previous: &Previous) -> bool {
        pending.previous == *previous && self.review.same_root(&pending.observation.review)
    }

    fn input(&self) -> Result<DecisionInput> {
        Ok(DecisionInput {
            turn: i32::from(self.position.day()) - 1,
            surface: match self.hand {
                Choice::Command(..) => DecisionSurface::Train,
                Choice::Plan(_) => DecisionSurface::Auxiliary,
            },
            hand_official_score: self.review.basis()?,
            // 遗憾以全部精搜候选的官方均分为准。搜索分还包含技能 Pt 偏好和失败惩罚。
            best_official_score: self
                .candidates
                .iter()
                .map(|(_, score)| *score)
                .reduce(f64::max)
                .context("缺少精搜候选")?,
            rollout_stdev: self.stdev,
            career_failed_rate: self.failed,
            hard_quit_triggered: false,
        })
    }

    // 后继帧只确认实选。计划在旧局面上归一化，复评只接收旧表下标或基策。
    fn settle(&self, pioneer: &Value, tracker: &mut LuckTracker) -> Result<Previous> {
        let actual = match self.position.planning_period() {
            Some(period) => Choice::plan(pioneer, period, &self.review),
            None => Choice::command(pioneer, self.position.day()),
        };
        let Some(choice) = actual else {
            return Ok(Previous::Unmatched);
        };
        let index = self.candidates.iter().position(|(c, _)| *c == choice);
        let reviewed = match index {
            Some(i) => self.review.evaluate(i),
            None if choice == self.hand => self.review.evaluate_hand(),
            None => return Ok(Previous::Unmatched),
        };
        let pair = match reviewed {
            Ok(pair) => pair,
            Err(e) => return Ok(Previous::Unavailable(format!("{e:#}"))),
        };
        let decision = self.input()?;
        ensure!(pair.hand_official == decision.hand_official_score, "上次基策复评不一致");
        tracker.record_actual(ActualChoiceInput {
            hand_official_score: decision.hand_official_score,
            best_official_score: decision.best_official_score,
            // 基策落选时没有同口径的精搜分。遗憾两端取同值，该段不计遗憾。
            actual_official_score: index.map_or(decision.best_official_score, |i| self.candidates[i].1),
            unbiased_actual_official_score: Some(pair.actual_official),
        })?;
        Ok(Previous::Matched {
            index,
            recommended: index == Some(self.chosen),
            pair,
        })
    }

    fn details(&self, previous: &Previous, reused: bool) -> Result<Value> {
        let hand = match &self.hand {
            Choice::Command(id, race) => json!({"command_id": id, "program_id": race}),
            Choice::Plan(plan) => json!({"target_state_ids": plan.targets()}),
        };
        let basis = self.review.basis()?;
        let mut details = json!({
            "hand_action": hand,
            "hand_official_score": basis,
            "official_scores": self.candidates.iter().map(|(_, score)| score).collect::<Vec<_>>(),
            "recheck_source": "hand",
            "recheck_official_score": basis,
            "recheck_n": self.review.samples_per_action(),
            "reused": reused,
            "previous_index": null,
            "previous_pair": null,
        });
        previous.describe(&mut details);
        Ok(details)
    }
}

#[derive(PartialEq)]
enum Previous {
    Start,
    Unmatched,
    Unavailable(String),
    Matched {
        index: Option<usize>,
        recommended: bool,
        pair: PairedScores,
    },
}

impl Previous {
    fn describe(&self, details: &mut Value) {
        let source = match self {
            Self::Start => "start",
            Self::Unmatched => "unmatched",
            Self::Unavailable(message) => {
                details["previous_error"] = json!(message);
                "unavailable"
            }
            Self::Matched { index, recommended, pair } => {
                details["previous_index"] = json!(index);
                details["previous_pair"] = json!({
                    "hand_official_score": pair.hand_official,
                    "actual_official_score": pair.actual_official,
                    "same_as_hand": pair.same_as_hand,
                    "samples_per_action": pair.samples_per_action,
                    "total_samples": pair.total_samples,
                });
                if *recommended { "recommended" } else { "other" }
            }
        };
        details["previous_choice"] = json!(source);
    }
}

struct Pending {
    observation: Arc<Observation>,
    previous: Previous,
    // 仅保留前一决策及其尚未结算实选的快照。同位置更正历史时从这里替换整个区间。
    prior: Option<Arc<Observation>>,
    before: LuckTracker,
}

pub(crate) struct Session {
    tracker: LuckTracker,
    pending: Option<Pending>,
    // 保留最近一次有效决策的位置，即使 pending 被中断也能识别同回合阶段回退。
    last_position: Option<DecisionPoint>,
    // 实际核验过的强制目标赛，仅保留最近一段和待结算区间的证据。
    forced_races: BTreeMap<u8, u32>,
}

impl Session {
    pub(crate) fn new() -> Result<Self> {
        let config = P90Config {
            enabled: false,
            quit_on_hard_event: false,
            ..P90Config::default()
        };
        Ok(Self {
            tracker: LuckTracker::new(config, MAX_TURN)?,
            pending: None,
            last_position: None,
            forced_races: BTreeMap::new(),
        })
    }

    // 丢弃未确认的实选，保留此前已入账的区间与最近观测位置。
    pub(crate) fn interrupt(&mut self) {
        self.pending = None;
        self.forced_races.clear();
    }

    pub(crate) fn is_pending_at(&self, turn: i32, plan: bool) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| Some(p.observation.position) == DecisionPoint::new(turn, plan))
    }

    // 强制单选不产生观测，但同日从规划回到目标赛仍属于回退。
    pub(crate) fn forced(&mut self, turn: i32, plan: bool, target: Option<u32>) {
        let Some(current) = DecisionPoint::new(turn, plan) else {
            return;
        };
        if let Some(old) = self.last_position {
            if old > current {
                self.tracker.reset();
                self.last_position = None;
                self.interrupt();
            } else if old == current {
                self.interrupt();
            }
        }
        if !plan && self.pending.is_some() {
            self.forced_races.retain(|&day, _| day < current.day());
            if let Some(program) = target {
                self.forced_races.insert(current.day(), program);
            }
        }
    }

    // 先在副本上结算，调用方复核当前帧后才替换会话。重入完全相同的决策点不重复复评。
    pub(crate) fn prepare(
        &self,
        obs: impl Into<Arc<Observation>>,
        pioneer: &Value,
        extra: &mut Value,
    ) -> Result<Option<Self>> {
        let obs = obs.into();
        let current = self.pending.as_ref().filter(|p| p.observation.position == obs.position);
        let (before, prior) = if let Some(p) = current {
            (p.before.clone(), p.prior.clone())
        } else if self.last_position.is_some_and(|old| old > obs.position) {
            let mut reset = self.tracker.clone();
            reset.reset();
            (reset, None)
        } else {
            (
                self.tracker.clone(),
                self.pending.as_ref().map(|p| p.observation.clone()),
            )
        };
        let mut tracker = before.clone();
        // 即使搜索局面完全相同，实选历史也可能有补录或更正。结算在快照副本中完成。
        let previous = match &prior {
            Some(old) if obs.follows(old, pioneer, &self.forced_races) => old.settle(pioneer, &mut tracker)?,
            None if before.snapshot().is_none() => Previous::Start,
            _ => Previous::Unmatched,
        };
        if current.is_some_and(|p| obs.repeats(p, &previous)) {
            self.write(extra, true)?;
            return Ok(None);
        }
        tracker.observe_decision(obs.input()?)?;
        let mut forced_races = self.forced_races.clone();
        forced_races.retain(|&day, _| prior.as_ref().is_some_and(|old| day >= old.position.day()));
        let last_position = Some(obs.position);
        let next = Self {
            tracker,
            pending: Some(Pending {
                observation: obs,
                previous,
                prior,
                before,
            }),
            last_position,
            forced_races,
        };
        next.write(extra, false)?;
        Ok(Some(next))
    }

    fn write(&self, extra: &mut Value, reused: bool) -> Result<()> {
        let snap = self.tracker.snapshot().context("缺少运气快照")?;
        let pending = self.pending.as_ref().context("缺少待核实的选择")?;
        let mut details = pending.observation.details(&pending.previous, reused)?;
        details["mid_entry"] = json!(snap.mid_entry);
        extra["pure_luck_total"] = json!(snap.total_luck.round() as i64);
        extra["pure_luck_delta"] = json!(snap.delta_luck.map(|x| x.round() as i64));
        extra["skill_gain_total"] = json!(snap.total_skill.round() as i64);
        extra["regret_total"] = json!(snap.total_regret.round() as i64);
        extra["luck_z"] = json!(rounded_z(snap.luck_z));
        extra["luck"] = details;
        Ok(())
    }
}

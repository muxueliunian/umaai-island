//! 无人岛基策的只读估值。五维使用引擎原值和官方查分表，其他资源折为同量纲的边际分。

mod events;
mod resources;

use anyhow::{Context, Result, ensure};
use umaai_core::Data;
use umaai_core::gamedata::EventData;
use umaai_core::score::status_point;
use umasim::game::{FriendOutState, Game, UmaFlagsExt};

use crate::config::{IslandTrainerConfig, PlanningWeights};
use crate::game::{Action, EvalState, IslandGame, TrainingPreview, apply_layer};

/// 无内部随机状态的局面、动作及事件估值器。所有输入均为已知的行动前信息。
#[derive(Clone, Copy, Default)]
pub struct IslandValue {
    weights: IslandTrainerConfig,
}

/// 一次决策共用的只读局面、换算系数和余下用券机会。
pub(crate) struct Board<'a> {
    game: &'a IslandGame,
    state: EvalState,
    weights: &'a IslandTrainerConfig,
    planning: PlanningWeights,
    day: u8,
    later_ticket_days: u8,
    pt: f64,
    hint: f64,
}

impl IslandValue {
    /// 指定五维、技能 Pt、风险及剧本资源的评分权重。
    pub fn new(weights: IslandTrainerConfig) -> Self {
        Self { weights }
    }

    fn board<'a>(&'a self, game: &'a IslandGame) -> Result<Board<'a>> {
        let day = u8::try_from(game.turn())?.checked_add(1).context("游戏回合溢出")?;
        ensure!(day <= 78, "游戏回合越界");
        let rules = &Data::get()?.consts;
        let pt = f64::from(rules.pt_score_rate * game.uma().flags.pt_score_rate_factor()) * self.weights.pt_favor_rate;
        Ok(Board {
            game,
            state: game.eval_state(),
            weights: &self.weights,
            planning: PlanningWeights::new(&self.weights, &game.card_type_count),
            day,
            later_ticket_days: 0,
            pt,
            hint: pt * f64::from(rules.hint_pt_rate) * self.weights.hint_weight,
        })
    }

    /// 为整组候选计算一次末期可用券日数，扣除剧本默认目标与已选分支占用的日期。
    pub(crate) fn action_board<'a>(&'a self, game: &'a IslandGame) -> Result<Board<'a>> {
        let mut board = self.board(game)?;
        if (65..=72).contains(&board.day) && board.state.tickets > 0 {
            for day in board.day + 1..=72 {
                if !game.projected_goal_race(usize::from(day))? {
                    board.later_ticket_days += 1;
                }
            }
        }
        Ok(board)
    }

    /// 返回已取得的加权评分和剩余资源价值。灵感按配置折减，此值不充当搜索终局评分。
    pub fn score_state(&self, game: &IslandGame) -> Result<f64> {
        let board = self.action_board(game)?;
        let uma = game.uma();
        let mut score =
            f64::from(uma.skill_score) + board.pt * f64::from(uma.skill_pt) + board.hint * f64::from(uma.total_hints);
        for (i, &status) in uma.five_status.iter().enumerate() {
            let raw = status.min(uma.five_status_limit[i]);
            score += self.weights.status_weights[i] * f64::from(status_point(raw));
        }
        if board.day < 78 && !game.career_failed() {
            score +=
                board.vital(uma.vital) + board.mood(uma.motivation - 1) + board.resources()? + board.flags(&uma.flags);
        }
        finite(score)
    }

    /// 返回单个合法候选相对当前局面的预期收益。训练采用游戏层的双层预览和面板失败率。
    pub fn score_action(&self, game: &IslandGame, action: &Action) -> Result<f64> {
        self.action_board(game)?.action(action)
    }

    /// 按事件内的原始选项下标计算各结果的加权期望。越界或无有效结果时报错。
    pub fn score_event_choice(&self, game: &IslandGame, event: &EventData, choice: usize) -> Result<f64> {
        finite(self.board(game)?.event(event, choice, 1.0)?)
    }
}

fn finite(score: f64) -> Result<f64> {
    ensure!(score.is_finite(), "估值非有限数");
    Ok(score)
}

impl Board<'_> {
    /// 今天若不用券，是否有岛训券无法在 T73 前用完。
    pub(crate) fn ticket_due(&self) -> bool {
        (65..=72).contains(&self.day) && self.state.tickets > self.later_ticket_days
    }

    /// 仅对当前局面的合法候选求边际分，不重复预测目标赛。
    pub(crate) fn action(&self, action: &Action) -> Result<f64> {
        let score = match action {
            Action::Plan(plan) => self.plan(plan)?,
            Action::Train(_) | Action::IslandTrain => self.training(action)?,
            Action::Race | Action::TargetRace | Action::FinalRace => self.race(action)?,
            Action::Rest => self.rest()?,
            Action::CampOuting => self.recover(40) + self.motivation(1),
            Action::Outing => self.outing()?,
            Action::TuckerOuting => self.tucker()?,
            Action::Clinic => self.recover(20) + self.cure(),
        };
        finite(score)
    }

    fn horizon(&self) -> f64 {
        f64::from(78 - self.day) / 77.0
    }

    // 接近上限时给后续评价会、结局等固定奖励留余量。实际增量先由游戏规则截断。
    fn marginal(&self, i: usize, before: i32, after: i32) -> f64 {
        let room = self.game.uma().five_status_limit[i] - before.max(after);
        let taper = (f64::from(room) / 160.0).clamp(0.0, 1.0);
        let discount = self.weights.cap_discount + (1.0 - self.weights.cap_discount) * taper;
        f64::from(status_point(after) - status_point(before)) * self.weights.status_weights[i] * discount
    }

    fn vital(&self, amount: i32) -> f64 {
        let value = f64::from(amount.max(0));
        let curve = value.min(50.0) * self.weights.vital_curve
            + (value - 50.0).clamp(0.0, 20.0) * 0.7
            + (value - 70.0).max(0.0) * 0.25;
        let premium = match self.day {
            34..=36 | 58..=60 | 70..=72 => 1.6,
            77.. => 0.0,
            _ => 1.0,
        };
        curve * premium * self.weights.vital_weight
    }

    fn recover(&self, gain: i32) -> f64 {
        let uma = self.game.uma();
        self.vital(uma.vital.saturating_add(gain).min(uma.max_vital)) - self.vital(uma.vital)
    }

    fn mood(&self, levels: i32) -> f64 {
        f64::from(levels) * self.weights.motivation_weight * (f64::from(78 - self.day) / 8.0).min(1.0)
    }

    fn motivation(&self, gain: i32) -> f64 {
        let uma = self.game.uma();
        if gain < 0 && uma.flags.positive_thinking_count > 0 {
            return -self.mood(1) * 0.35;
        }
        self.mood(uma.motivation.saturating_add(gain).clamp(1, 5) - uma.motivation)
    }

    fn training(&self, action: &Action) -> Result<f64> {
        let preview = self.game.training_preview(action)?;
        let island = *action == Action::IslandTrain;
        let mut success = f64::from(preview.raw_gain[5]) * self.pt
            + self.recover(preview.vitality)
            + self.development(preview.development, island)?
            + self.partners(&preview, island)?;
        // raw_gain 已含上下两层分别跨 1200、封顶后的原值增量。
        for (i, &before) in self.game.uma().five_status.iter().enumerate() {
            success += self.marginal(i, before, before + preview.raw_gain[i]);
        }
        if preview.failure_rate == 0 {
            return Ok(success);
        }
        let Action::Train(slot) = action else {
            anyhow::bail!("岛训练不应有失败率");
        };
        let p = f64::from(preview.failure_rate) / 100.0;
        let failure = self.failure(usize::from(*slot), &preview)? - self.weights.failure_penalty;
        Ok((1.0 - p) * success + p * failure)
    }

    fn failure(&self, slot: usize, preview: &TrainingPreview) -> Result<f64> {
        if slot == 4 {
            return Ok(self.recover(preview.failure_vitality));
        }
        let severe = preview.failure_rate >= 30;
        let mut loss = self.recover(preview.failure_vitality + if severe { 10 } else { 0 })
            + self.motivation(if severe { -2 } else { -1 });
        let uma = self.game.uma();
        if severe && uma.flags.lucky_count == 0 && uma.flags.ill.is_empty() {
            loss -= self.cure();
        }
        for (i, &before) in uma.five_status.iter().enumerate() {
            let fixed = match (i == slot, severe) {
                (true, true) => -10,
                (true, false) => -5,
                _ => 0,
            };
            let score = |delta| -> Result<f64> {
                let after = apply_layer(before, uma.five_status_limit[i], delta)?;
                Ok(self.marginal(i, before, after))
            };
            // 重伤额外无放回抽两项，每项概率 2/5，可与主项叠加后一次扣减。
            loss += if severe {
                0.6 * score(fixed)? + 0.4 * score(fixed - 10)?
            } else {
                score(fixed)?
            };
        }
        Ok(loss)
    }

    fn partners(&self, preview: &TrainingPreview, island: bool) -> Result<f64> {
        let mut value = 0.0;
        for (slot, card) in self.game.deck().iter().enumerate() {
            let present = preview.partner_mask & (1 << slot) != 0;
            if !island && !present {
                continue;
            }
            let gain = if card.card_type < 5 { 7 } else { 4 };
            let gain = gain + if island { 3 } else { 0 };
            value += self.bond_gain(slot, gain)?;
            if present && Some(card.card_id) == self.game.friend.card_id {
                value += match self.game.friend.out_state {
                    FriendOutState::UnClicked => self.motivation(1) + self.weights.tucker_weight * 30.0,
                    FriendOutState::BeforeUnlock => self.weights.tucker_weight * 8.0,
                    FriendOutState::AfterUnlock => self.weights.tucker_weight * 3.0,
                    FriendOutState::Away => 0.0,
                };
            }
        }
        let mut hints = 0.0;
        for &slot in &preview.hint_candidates {
            hints += self.hint + self.bond_gain(slot, 5)?;
        }
        if !preview.collect_all && preview.hint_candidates.len() > 1 {
            hints /= preview.hint_candidates.len() as f64;
        }
        Ok(value + hints)
    }
}

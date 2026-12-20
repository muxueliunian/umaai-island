//! 无人岛基策的只读估值。五维使用引擎原值和官方查分表，其他资源折为同量纲的边际分。

mod events;
#[cfg(test)]
mod injury_tests;
mod online;
mod resources;

pub use online::{EventPresentation, EventRestoreError, EventRoot};

use anyhow::{Context, Result, ensure};
use umaai_core::Data;
use umaai_core::gamedata::EventData;
use umaai_core::score::status_point;
use umasim::game::{FriendOutState, Game, UmaFlagsExt};

use crate::config::{IslandTrainerConfig, PlanningWeights};
use crate::game::{Action, Admission, EvalState, IslandGame, Training, TrainingFailure, apply_layer};

/// 无内部随机状态的局面、动作及事件估值器。所有输入均为已知的行动前信息。
#[derive(Clone, Copy, Default, PartialEq)]
pub struct IslandValue {
    weights: IslandTrainerConfig,
}

/// 一次决策共用的只读局面、换算系数和余下用券机会。
pub(crate) struct Board<'a> {
    game: &'a IslandGame,
    previews: Admission<'a>,
    state: EvalState,
    weights: &'a IslandTrainerConfig,
    planning: PlanningWeights,
    day: u8,
    later_ticket_days: u8,
    margins: [StatusMargin; 5],
    pt: f64,
    hint: f64,
}

// 每轴只看本局已积累的原值。以一期长度平滑开局，避免把初始属性当作单回合增量。
struct StatusMargin {
    available: i32,
    projection: f64,
}

impl StatusMargin {
    fn forecast(game: &IslandGame, state: EvalState, day: u8) -> [Self; 5] {
        // 按好评及正常结局的最低档估计预留量，奖励按 1200 以上向下归偶。
        let reviews = state.window.map_or(0, |window| {
            [(12, 4), (24, 10), (36, 14), (48, 20), (60, 24)]
                .into_iter()
                .filter(|&(end, _)| end >= window.check_point_turn())
                .map(|(_, gain)| gain)
                .sum::<i32>()
        });
        let reserve = reviews + if day < 78 { 44 } else { 0 };
        let limits = game.reachable_status_limits();
        let horizon = f64::from(78 - day) / (f64::from(day) + 12.0);
        std::array::from_fn(|i| Self {
            available: limits[i] - reserve,
            projection: (f64::from(game.uma().five_status[i]) * horizon).max(160.0),
        })
    }

    fn taper(&self, status: i32) -> f64 {
        (f64::from(self.available - status) / self.projection).clamp(0.0, 1.0)
    }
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
        let state = game.eval_state();
        Ok(Board {
            game,
            previews: Admission::new(game),
            state,
            margins: StatusMargin::forecast(game, state, day),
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

    /// 为同一决策点的合法候选准备只读评分函数，共用一次局面快照和用券机会估计。
    pub fn prepare_actions<'a>(&'a self, game: &'a IslandGame) -> Result<impl Fn(&Action) -> Result<f64> + 'a> {
        let board = self.action_board(game)?;
        Ok(move |action: &Action| board.action(action))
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
        self.prepare_actions(game)?(action)
    }

    /// 按事件内的原始选项下标计算各结果的加权期望。越界或无有效结果时报错。
    pub fn score_event_choice(&self, game: &IslandGame, event: &EventData, choice: usize) -> Result<f64> {
        finite(self.board(game)?.event(event, choice, 1.0)?)
    }

    pub(crate) fn event_development(&self, game: &IslandGame, gain: u16) -> Result<f64> {
        if gain == 0 {
            return Ok(0.0);
        }
        finite(self.board(game)?.development(gain, false)?)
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
        let taper = self.margins[i].taper(before.max(after));
        let discount = self.weights.cap_discount + (1.0 - self.weights.cap_discount) * taper;
        f64::from(status_point(after) - status_point(before)) * self.weights.status_weights[i] * discount
    }

    fn vital(&self, amount: i32) -> f64 {
        let value = f64::from(amount.max(0));
        // 约 50 体力进入安全训练区，每多 20 体力可再负担一次训练。
        // 最后几回合只计还能用掉的储备。所有体力变化共用同一条曲线。
        let remaining = 77_u8.saturating_sub(self.day).div_ceil(2);
        let usable = 20.0 * f64::from(remaining.saturating_sub(1).min(2));
        let curve = value.min(50.0) * 0.7
            + (value - 50.0).clamp(0.0, usable) * self.weights.vital_curve
            + (value - 50.0 - usable).max(0.0) * 0.25;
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
        let training = self.previews.training_preview(action)?;
        let island = *action == Action::IslandTrain;
        let reward = &training.success;
        let mut success = f64::from(reward.raw_gain[5]) * self.pt
            + self.recover(reward.vitality)
            + self.development(reward.development, island)?
            + self.partners(&training, island)?;
        // raw_gain 已含上下两层分别跨 1200、封顶后的原值增量。
        for (i, &before) in self.game.uma().five_status.iter().enumerate() {
            success += self.marginal(i, before, before + reward.raw_gain[i]);
        }
        if training.failure.rate == 0 {
            return Ok(success);
        }
        let Action::Train(slot) = action else {
            anyhow::bail!("岛训练不应有失败率");
        };
        let p = f64::from(training.failure.rate) / 100.0;
        let failure = self.failure(usize::from(*slot), training.failure)? - self.weights.failure_penalty;
        Ok((1.0 - p) * success + p * failure)
    }

    fn failure(&self, slot: usize, failure: TrainingFailure) -> Result<f64> {
        let TrainingFailure { rate, vitality } = failure;
        if slot == 4 {
            return Ok(self.recover(vitality));
        }
        let uma = self.game.uma();
        let on_hit = self.flags(&self.game.bad_trainer_flags()) - self.flags(&uma.flags);
        let mut expected = 0.0;
        for (chance, injury) in IslandGame::injury_branches(slot, rate)? {
            let stats = injury.expected_stats(|i, delta| {
                let before = uma.five_status[i];
                let after = apply_layer(before, uma.five_status_limit[i], delta)?;
                Ok(self.marginal(i, before, after))
            })?;
            let effect = stats
                + self.recover(vitality + injury.vitality)
                + self.motivation(injury.motivation)
                + injury.bad_trainer * on_hit;
            expected += chance * effect;
        }
        Ok(expected)
    }

    fn partners(&self, training: &Training, island: bool) -> Result<f64> {
        let mut value = 0.0;
        for (slot, card) in self.game.deck().iter().enumerate() {
            let present = training.has_support(slot);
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
        let (slots, collect_all) = training.hints();
        let count = slots.len();
        let mut hints = 0.0;
        for slot in slots {
            hints += self.hint + self.bond_gain(slot, 5)?;
        }
        if !collect_all && count > 1 {
            hints /= count as f64;
        }
        Ok(value + hints)
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use umasim::trainer::RandomTrainer;

    use super::*;
    use crate::game::{HomeCommands, test_game, test_race_panel};

    #[test]
    fn status_margin_uses_reachable_caps_and_time_equally_on_all_axes() -> Result<()> {
        let mut game = test_game()?;
        game.uma.five_status = [1300; 5];
        game.uma.five_status_limit = [1801; 5];
        let mut state = game.eval_state();
        let early = StatusMargin::forecast(&game, state, 12);
        state.window = None;
        let late = StatusMargin::forecast(&game, state, 70);
        for (first, last) in early.iter().zip(late) {
            assert_eq!(first.available, 1800 - 72 - 44);
            assert!(first.taper(1320) < last.taper(1320));
            assert_eq!(first.taper(first.available), 0.0);
            assert_eq!(last.taper(1320), 1.0);
        }
        Ok(())
    }

    #[test]
    fn recovery_values_safe_training_capacity_and_respects_the_limit() -> Result<()> {
        let mut game = test_game()?;
        game.uma.vital = 30;
        game.uma.max_vital = 100;
        let value = IslandValue::default();
        let mut board = value.action_board(&game)?;
        assert!(board.recover(50) > 10.0 * board.recover(5));
        assert_eq!(board.recover(70), board.recover(100));
        assert!(board.vital(90) - board.vital(80) > board.vital(100) - board.vital(90));
        board.day = 77;
        assert_eq!(board.recover(50), 0.0);
        Ok(())
    }

    #[test]
    fn optional_race_incentive_tracks_the_projected_fan_shortfall() -> Result<()> {
        let mut game = test_race_panel(102902, 20)?;
        game.set_race_filter(20, 1)?;
        let value = IslandValue::default();
        let mut last_score = f64::INFINITY;
        for (ground, distance) in [(7, 6), (5, 7), (7, 4), (3, 7)] {
            game.set_race_aptitudes(crate::Aptitudes {
                ground: [ground; 2],
                distance: [distance; 4],
                style: [1; 4],
            })?;
            let fans = game.race_fans_preview(20, 633)?;
            let score = value.score_action(&game, &Action::Race)?;
            assert!(score < last_score);
            last_score = score;
            let mut enough = game.clone();
            enough.set_fan_count(20, 1000)?;
            let incentive = score - value.score_action(&enough, &Action::Race)?;
            assert!((incentive - 1000.0 * f64::from(fans.min(650)) / 650.0).abs() < 1e-8);
        }
        Ok(())
    }

    #[test]
    fn prepared_race_and_training_keep_independent_checks_in_either_order() -> Result<()> {
        let game = test_race_panel(106201, 69)?;
        let before = game.clone();
        let value = IslandValue::default();
        let train = Action::Train(0);
        let race = Action::Race;
        let invalid = Action::TargetRace;
        let expected = game.race_development_preview(&invalid).unwrap_err();
        for [first, second] in [[&train, &race], [&race, &train]] {
            let score = value.prepare_actions(&game)?;
            let first_score = value.score_action(&game, first)?.to_bits();
            assert_eq!(score(first)?.to_bits(), first_score);
            assert_eq!(score(&invalid).unwrap_err().to_string(), expected.to_string());
            assert_eq!(score(second)?.to_bits(), value.score_action(&game, second)?.to_bits());
            assert_eq!(score(first)?.to_bits(), first_score);
        }
        assert_eq!(game, before);
        Ok(())
    }

    #[test]
    fn prepared_training_checks_each_action_in_the_original_order() -> Result<()> {
        let mut game = test_game()?;
        let value = IslandValue::default();
        {
            let score = value.prepare_actions(&game)?;
            let _: &(dyn Send + Sync) = &score;
            for action in [Action::Train(5), Action::Train(0)] {
                let error = score(&action).err().context("尚未进入行动阶段")?;
                let expected = game.training_preview(&action).err().context("预览应失败")?;
                assert_eq!(error.to_string(), expected.to_string());
            }
        }

        game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(7))?;
        assert!(game.next());
        game.set_home_commands(1, HomeCommands::new(&[101, 105, 102, 3101], &[105], None))?;
        let before = game.clone();
        let score = value.prepare_actions(&game)?;
        let speed = score(&Action::Train(0))?;
        for action in [Action::Train(1), Action::IslandTrain, Action::Train(5)] {
            let error = score(&action).err().context("候选应被拒绝")?;
            let expected = game.training_preview(&action).err().context("预览应失败")?;
            assert_eq!(error.to_string(), expected.to_string());
        }
        let power = Action::Train(2);
        assert_eq!(score(&power)?, value.score_action(&game, &power)?);
        assert_eq!(score(&Action::Train(0))?, speed);
        assert_eq!(game, before);
        Ok(())
    }
}

//! 三模式训练预览与结算。预览只读行动前状态，实际行动在同一份计算结果上处理成败。

mod history;
mod numeric;
mod panel;
#[cfg(test)]
mod progression;
mod support;

use anyhow::{Context, Result, ensure};
use rand::Rng;
use umaai_core::Data;
use umaai_core::gamedata::ActionValue;

use super::commands::Admission;
use super::rewards::apply_layer;
use super::roster::TrainingSetup;
use super::{Action, IslandGame, LearnedSkills, Participants, schedule};
pub(super) use history::SupportHistory;
pub use panel::{PanelContext, PanelInput, PanelSeat};
use support::SupportEffects;

/// 一项可选训练的成功预览。各层按速、耐、力、根、智、技能 Pt 排列。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrainingPreview {
    /// 主页层，五维已按 1200 和当前上限换算。
    pub lower: [i32; 6],
    /// 剧本追加层，从主页层结算后的位置开始换算。
    pub upper: [i32; 6],
    /// 成功时的体力变化，尚未按当前体力上限截断。
    pub vitality: i32,
    /// 面板显示的失败百分比。
    pub failure_rate: u8,
    /// 失败时行动本身的体力变化，不含行动后重伤回复。
    pub(crate) failure_vitality: i32,
    /// 实际同训支援卡的位集，最低位为第一个卡槽，包含塔克。
    pub(crate) partner_mask: u8,
    /// 成功时获得的发展 Pt。
    pub development: u16,
    /// 可领取灵感的卡组槽位，从零开始。
    pub hint_candidates: Vec<usize>,
    /// 是否同时领取全部标记。
    pub collect_all: bool,
    /// 写入引擎时使用的五维原值增量和技能 Pt 增量。
    pub raw_gain: [i32; 6],
}

fn training_value(status_pt: [i32; 6], vital: i32) -> ActionValue {
    ActionValue {
        status_pt,
        vital,
        ..Default::default()
    }
}

impl TrainingPreview {
    pub(super) fn value(&self) -> ActionValue {
        training_value(self.raw_gain, self.vitality)
    }
}

impl Admission<'_> {
    /// 检查本项训练的准入条件并计算成败两种结果。
    pub(crate) fn training_preview(&self, action: &Action) -> Result<Training> {
        self.admit(action)?.calculate(action)
    }
}

/// 估值与行动共用的训练结果。仅在导出面板时换算展示值和收集灵感槽位。
pub(crate) struct Training {
    // 主页层结算后的五维原值，以及主页层单独获得的技能 Pt。
    middle: [i32; 6],
    pub(crate) success: TrainingSuccess,
    pub(crate) failure: TrainingFailure,
    participants: Participants,
}

/// 训练成功时的五维原值和技能 Pt 增量、体力变化及发展 Pt。
pub(crate) struct TrainingSuccess {
    pub(crate) raw_gain: [i32; 6],
    pub(crate) vitality: i32,
    pub(crate) development: u16,
}

/// 面板失败百分比及失败时行动本身的体力变化，不含重伤回复。
#[derive(Clone, Copy)]
pub(crate) struct TrainingFailure {
    pub(crate) rate: u8,
    pub(crate) vitality: i32,
}

impl Training {
    /// 指定卡槽的支援卡是否实际参训。
    pub(crate) fn has_support(&self, slot: usize) -> bool {
        self.participants.has_support(slot)
    }

    /// 按卡组顺序枚举灵感标记，并返回本次是否全部领取。
    pub(crate) fn hints(&self) -> (impl ExactSizeIterator<Item = usize> + '_, bool) {
        (self.participants.hint_slots(), self.participants.all_hints())
    }

    fn into_preview(self, before: [i32; 5]) -> TrainingPreview {
        let success = self.success;
        let mut lower = self.middle;
        let mut upper = [0; 6];
        for (i, current) in before.into_iter().enumerate() {
            let middle = displayed(self.middle[i]);
            lower[i] = middle - displayed(current);
            upper[i] = displayed(current + success.raw_gain[i]) - middle;
        }
        upper[5] = success.raw_gain[5] - lower[5];
        TrainingPreview {
            lower,
            upper,
            vitality: success.vitality,
            failure_rate: self.failure.rate,
            failure_vitality: self.failure.vitality,
            partner_mask: self.participants.support_mask(),
            development: success.development,
            hint_candidates: self.participants.hint_candidates(),
            collect_all: self.participants.all_hints(),
            raw_gain: success.raw_gain,
        }
    }
}

// 只读行动前的支援固有条件。技能 Pt 和灵感等级均不代表已经学会的技能数。
struct TrainingConditions<'a> {
    participants: &'a Participants,
    ordinary_level: Option<usize>,
    vital: i32,
    max_vital: i32,
    learned_skills: LearnedSkills,
    fans: Option<u32>,
    friend_counts: [u8; 6],
}

impl IslandGame {
    /// 在当前行动决策点预览一项合法训练。不会改变人员分布、灵感或随机流。
    pub fn training_preview(&self, action: &Action) -> Result<TrainingPreview> {
        self.ensure_action(action)?;
        self.display_training(action)
    }

    fn display_training(&self, action: &Action) -> Result<TrainingPreview> {
        Ok(self.calculate(action)?.into_preview(self.base.uma.five_status))
    }

    fn calculate(&self, action: &Action) -> Result<Training> {
        let day = self.day()?;
        let command = action.command_id(day)?.context("建设没有训练收益")?;
        let TrainingSetup { participants, facility } = self.training_setup(action, command, &self.built()?)?;
        let island = *action == Action::IslandTrain;
        let ordinary = !island && !schedule::camp(day);
        let evaluation = self.bonuses()?;
        let mut basis = facility.base;
        let mut percent = facility.upper;
        let mut failure_vitality = facility.failure_vitality;
        let training = match action {
            Action::Train(index) => Some(usize::from(*index)),
            _ => None,
        };
        let level = training.map(|slot| self.effective_level(slot));
        let ordinary_level = level.filter(|_| ordinary);
        if let (Some(slot), Some(level)) = (training, ordinary_level) {
            basis = self.data.ordinary_row(slot, level)?;
            percent.fill(evaluation.map_or(0, |b| i32::from(b.training())));
            if slot == 4 {
                failure_vitality = basis[6];
            }
        }
        let uma = &self.base.uma;
        let conditions = TrainingConditions {
            participants: &participants,
            ordinary_level,
            vital: uma.vital,
            max_vital: uma.max_vital,
            learned_skills: self.learned_skills,
            fans: self.fans,
            friend_counts: self.support_history.friend_counts,
        };
        let effects = SupportEffects::resolve(&self.base.deck, &self.card_effects, &conditions, island)?;
        let heads = if island {
            let (outside, inside) = participants.support_counts();
            5 * i32::from(outside) + i32::from(inside) + 2 * i32::from(participants.outside_pj())
        } else {
            5 * i32::from(participants.count())
        };
        let house = i32::from(participants.shining_count()) * facility.friendship_percent;
        let mut middle = effects.lower(
            &basis,
            &facility.bonus,
            &uma.five_status_bonus,
            uma.motivation,
            heads,
            house,
        )?;
        let mut raw_gain = [0; 6];
        for (i, lo) in middle.iter_mut().enumerate() {
            let hi = *lo * percent[i] / 100;
            let hi = if ordinary { hi } else { hi.min(100) };
            if i == 5 {
                raw_gain[i] = *lo + hi;
            } else {
                let current = uma.five_status[i];
                let limit = uma.five_status_limit[i];
                *lo = apply_layer(current, limit, *lo)?;
                let after = apply_layer(*lo, limit, hi)?;
                raw_gain[i] = after - current;
            }
        }

        let failure_rate = if let (Some(train), Some(level)) = (training, level) {
            let threshold = Data::get()?
                .consts
                .training_vital_threshold
                .get(train)
                .and_then(|row| row.get(level - 1))
                .context("缺少训练失败率阈值")?;
            let bias = if uma.flags.good_trainer {
                -2
            } else if uma.flags.bad_trainer {
                2
            } else {
                0
            };
            effects.failure(uma.vital, (threshold * 10.0).round() as i32, bias)?
        } else {
            0
        };
        let development = if (3..=60).contains(&day) {
            let bonus = evaluation.and_then(|b| b.development()).unwrap_or(0);
            let base = 60 + u32::from(participants.count()) * if island { 3 } else { 6 };
            let rate = 100 + u32::from(bonus) + 20 * u32::from(participants.shining_count() != 0);
            u16::try_from(base * rate / 100)?
        } else {
            0
        };
        Ok(Training {
            middle,
            success: TrainingSuccess {
                raw_gain,
                vitality: effects.vitality(basis[6])?,
                development,
            },
            failure: TrainingFailure {
                rate: failure_rate,
                vitality: failure_vitality,
            },
            participants,
        })
    }

    pub(super) fn roll_training(&mut self, action: &Action, rng: &mut impl Rng) -> Result<()> {
        let training = self.calculate(action)?;
        let failure = training.failure.rate;
        let success = failure == 0 || rng.random_range(0..100u8) >= failure;
        self.apply_training(action, training, success, rng)
    }

    #[cfg(test)]
    pub(super) fn settle_training(&mut self, action: &Action, success: bool, rng: &mut impl Rng) -> Result<()> {
        self.ensure_action(action)?;
        let training = self.calculate(action)?;
        self.apply_training(action, training, success, rng)
    }

    fn apply_training(&mut self, action: &Action, train: Training, success: bool, rng: &mut impl Rng) -> Result<()> {
        let day = self.day()?;
        let island = *action == Action::IslandTrain;
        ensure!(success || !island, "岛训练不能失败");
        let participants = &train.participants;
        if success {
            self.validate_training_bonds(participants)?;
        }
        let updated_counts = self.after_friend_training(participants, island, success)?;
        let gain = if success { train.success.development } else { 0 };
        self.record_action(day, gain, island)?;
        if success {
            self.note_training(action)?;
            self.support_history.friend_counts = updated_counts;
            let reward = train.success;
            self.base
                .uma
                .add_value(&training_value(reward.raw_gain, reward.vitality));
            if let Action::Train(slot) = *action {
                self.base.set_last_train(usize::from(slot));
                if !schedule::camp(day) {
                    self.base.train_level_count[usize::from(slot)] += 1;
                }
            }
            self.queue_tucker_training(participants.supports().map(|(slot, _)| slot))?;
            self.pending_hints = self.reward_participants(participants, rng)?;
        } else {
            let TrainingFailure { rate, vitality } = train.failure;
            let uma = &mut self.base.uma;
            uma.vital = (uma.vital + vitality).clamp(0, uma.max_vital);
            self.queue_training_failure(action, rate)?;
        }
        Ok(())
    }
}

pub(super) fn displayed(raw: i32) -> i32 {
    if raw <= 1200 { raw } else { 1200 + (raw - 1200) / 2 }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use umasim::game::Game;
    use umasim::trainer::RandomTrainer;

    use super::*;
    use crate::game::test_game;

    #[test]
    fn layers_round_separately_and_stop_at_the_raw_limit() -> Result<()> {
        // T61 跨线，T62 追加层只有原值 1，T66 的两段均为奇数。
        for (before, lo, hi, expected) in [(1195, 33, 8, 1218), (1219, 18, 1, 1229), (1292, 43, 45, 1335)] {
            let start = before + (before - 1200).max(0);
            let middle = apply_layer(start, 2500, lo)?;
            assert_eq!(displayed(apply_layer(middle, 2500, hi)?), expected);
        }
        let saturated = apply_layer(2496, 2500, 33)?;
        assert_eq!(saturated, 2500);
        assert_eq!(apply_layer(saturated, 2500, 10)?, 2500);
        assert!(apply_layer(1201, 1200, 1).is_err());
        Ok(())
    }

    #[test]
    fn failed_training_grants_neither_points_nor_bond_or_success() -> Result<()> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(3);
        while game.day()? != 5 || game.stage != crate::Stage::Train {
            game.run_stage(&RandomTrainer, &mut rng)?;
            assert!(game.next());
        }
        game.uma_mut().vital = 20;
        let before = game.clone();
        let speed = Action::Train(0);
        let preview = game.training_preview(&speed)?;
        assert!(preview.failure_rate > 0 && preview.development > 0);
        assert_eq!(game, before);
        for (slot, amount) in [(0, 0), (4, 5)] {
            let mut failed = game.clone();
            failed.settle_training(&Action::Train(slot), false, &mut rng)?;
            assert_eq!(failed.uma().vital, 20 + amount);
            assert_eq!(failed.uma().five_status, before.uma().five_status);
            assert_eq!(failed.uma().skill_pt, before.uma().skill_pt);
            assert_eq!(failed.persons(), before.persons());
            assert_eq!(failed.train_level_count, before.train_level_count);
            assert_eq!(failed.view(), before.view());
            assert!(failed.pending_hints.is_empty());
        }
        Ok(())
    }

    #[test]
    fn engine_and_manual_preview_share_one_training_calculation() -> Result<()> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(9);
        game.run_stage(&RandomTrainer, &mut rng)?;
        assert!(game.next());
        game.uma_mut().vital = 29;
        for i in 0..5 {
            let buffs = game.calc_training_buff(i)?;
            let preview = game.training_preview(&Action::Train(i as u8))?;
            assert_eq!(game.calc_training_value(&buffs, i)?, preview.value());
            assert_eq!(
                game.calc_training_failure_rate(&buffs, i)?,
                f32::from(preview.failure_rate)
            );
        }
        assert!(game.training_preview(&Action::Rest).is_err());
        assert!(game.training_preview(&Action::Train(5)).is_err());
        Ok(())
    }
}

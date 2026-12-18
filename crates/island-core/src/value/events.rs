//! 直接对结果行求期望；不调用结算、选取随机结果或构造推演分支。

use anyhow::{Context, Result, ensure};
use umaai_core::gamedata::{ActionValue, EventChoice, EventData, ExtraStatus};
use umaai_core::{Data, Ill, UmaFlags};
use umasim::game::{Game, UmaFlagsExt};

use super::{Board, apply_layer};
use crate::game::Action;

impl Board<'_> {
    pub(super) fn event(&self, event: &EventData, choice: usize, scale: f64) -> Result<f64> {
        let rows = event.choices.get(choice).context("事件选项越界")?;
        let target = self.game.event_person_target(event, self.game.persons());
        let friend = self.game.friend_event_ids.contains(&event.id);
        let mut total = 0.0;
        let mut score = 0.0;
        for row in rows {
            let weight = if rows.len() == 1 { 1 } else { row.prob };
            ensure!(weight >= 0, "事件结果概率为负");
            let mut value = row.value.clone();
            let mut extra = row.extra_status;
            if scale != 1.0 {
                let scaled = |x| (f64::from(x) * scale).floor() as i32;
                value.map_status(scaled);
                if let Some(extra) = &mut extra {
                    extra.map_value(scaled);
                }
            }
            if friend {
                value.map_status(|x| x * (100 + self.game.friend.event_bonus) / 100);
                if value.vital > 0 {
                    value.vital = value.vital * (100 + self.game.friend.vital_bonus) / 100;
                }
            }
            score += f64::from(weight) * (self.reward(&value, extra, target)? + self.flag_change(row));
            total += f64::from(weight);
        }
        ensure!(total > 0.0, "事件选项没有有效结果");
        Ok(score / total)
    }

    fn reward(&self, value: &ActionValue, extra: Option<ExtraStatus>, target: Option<usize>) -> Result<f64> {
        let uma = self.game.uma();
        let mut score = f64::from(value.status_pt[5]) * self.pt + f64::from(value.hint_level) * self.hint;
        for (i, &before) in uma.five_status.iter().enumerate() {
            let limit = uma.five_status_limit[i];
            let middle = apply_layer(before, limit, value.status_pt[i])?;
            score += self.marginal(i, before, middle);
            // 随机项在固定奖励之后入账，按无放回抽取的单项入选概率计边际。
            let (chance, gain) = match extra {
                Some(ExtraStatus::Random { count, value }) => (f64::from(count.min(5)) / 5.0, value),
                Some(ExtraStatus::LastTrain { value }) if self.game.last_train == Some(i) => (1.0, value),
                _ => continue,
            };
            score += chance * self.marginal(i, middle, apply_layer(middle, limit, gain)?);
        }
        let max = uma.max_vital.saturating_add(value.max_vital);
        let after = uma.vital.saturating_add(value.vital).min(max);
        score += self.vital(after) - self.vital(uma.vital)
            + self.motivation(value.motivation)
            + f64::from(value.max_vital) * self.weights.vital_weight * self.horizon();
        if let Some(slot) = target
            && value.friendship != 0
        {
            score += self.bond_gain(slot, value.friendship)?;
        }
        Ok(score)
    }

    fn flag_change(&self, row: &EventChoice) -> f64 {
        if row.add_flags.is_none() && row.remove_flags.is_none() {
            return 0.0;
        }
        let before = &self.game.uma().flags;
        let mut after = before.clone();
        if let Some(mut add) = row.add_flags.clone() {
            if after.lucky_count > 0 && (add.bad_trainer || !add.ill.is_empty()) {
                after.lucky_count -= 1;
                add.bad_trainer = false;
                add.ill = Ill::NONE;
            }
            after.add(&add);
        }
        if let Some(remove) = &row.remove_flags {
            after.remove(remove);
        }
        let adjustment = f64::from(after.pt_score_rate_factor() / before.pt_score_rate_factor() - 1.0);
        self.flags(&after) - self.flags(before) + adjustment * f64::from(self.game.uma().skill_pt) * self.pt
    }

    pub(super) fn flags(&self, flags: &UmaFlags) -> f64 {
        let buffs = i32::from(flags.aijiao)
            + i32::from(flags.good_trainer)
            + flags.positive_thinking_count
            + flags.lucky_count
            + flags.refresh_mind;
        let sick = !flags.ill.is_empty() || flags.bad_trainer;
        self.mood(buffs) * 0.4 - if sick { self.cure() } else { 0.0 }
    }

    pub(super) fn cure(&self) -> f64 {
        self.weights.failure_penalty * 1.6 * (self.horizon() * 8.0).min(1.0)
    }

    pub(super) fn rest(&self) -> Result<f64> {
        let mut score = 0.0;
        let mut total = 0.0;
        for (i, &weight) in Data::get()?.consts.rest_probs.iter().enumerate() {
            ensure!(weight >= 0, "休息权重为负");
            let gain = match i {
                0 => 30,
                1 => 50,
                _ => 70,
            };
            total += f64::from(weight);
            score += f64::from(weight) * self.recover(gain);
        }
        ensure!(total > 0.0, "休息没有有效结果");
        Ok(score / total)
    }

    pub(super) fn outing(&self) -> Result<f64> {
        let data = Data::get()?;
        let mut score = 0.0;
        for key in ["normal_outing_1", "normal_outing_2", "normal_outing_3"] {
            score += self.event(data.system_event(key)?, 0, 1.0)? / 3.0;
        }
        if self.day >= 25 && !self.game.uma().flags.doll {
            score += data.event_prob("doll")? * self.event(data.system_event("normal_outing_doll")?, 0, 1.0)?;
        }
        Ok(score)
    }

    pub(super) fn tucker(&self) -> Result<f64> {
        let (value, development) = self.game.tucker_outing_preview()?;
        let friend = &self.game.friend;
        let target = friend.card_id.and_then(|id| self.game.person_index_of_card(id));
        let remaining = friend.out_used.iter().filter(|&&used| !used).count();
        let progress = if remaining == 1 { 30.0 } else { 10.0 };
        Ok(self.reward(&value, None, target)?
            + self.development(development, false)?
            + progress * self.weights.tucker_weight)
    }

    pub(super) fn race(&self, action: &Action) -> Result<f64> {
        let development = self.game.race_development_preview(action)?;
        let mut score = self.development(development, false)?;
        let key = if *action == Action::Race {
            // 只在已经通过适性和资格检查的节目中取实际报名档位。
            let tier = self
                .game
                .optional_races()?
                .iter()
                .filter_map(|race| race.tier())
                .min()
                .context("自选比赛无可用档位")?;
            if self.game.fan_shortfall()? > 0 {
                score += 1_000.0;
            }
            if let [.., earlier, previous] = self.game.race_history()
                && earlier.day + 2 == self.day
                && previous.day + 1 == self.day
            {
                score += self.recover(-15) + self.motivation(-1);
            }
            match tier {
                1 => "race_g1",
                2 => "race_g2",
                3 => "race_g3",
                _ => "race_g4",
            }
        } else {
            match self.day {
                74 => "race_ura_qualifier",
                76 => "race_ura_semifinal",
                78 => "race_ura_final",
                _ => "race_career",
            }
        };
        let event = Data::get()?.system_event(key)?;
        let scale = f64::from(100 + self.game.uma().race_bonus) / 100.0;
        let mut best = self.event(event, 0, scale)?;
        if event.player_select {
            for index in 1..event.choices.len() {
                best = best.max(self.event(event, index, scale)?);
            }
        }
        Ok(score + best)
    }
}

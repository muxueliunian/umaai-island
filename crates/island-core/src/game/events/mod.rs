//! 面板生成前、行动后和评价会的剧本奖励与待处理事件。

mod effects;
mod hints;
mod race;
#[cfg(test)]
mod tests;
mod tucker;

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use umaai_core::{Data, Ill};
use umasim::game::{BaseAction, Game, PersonType};

use super::racing::Entry;
use super::{Action, IslandGame, apply_layer};
use crate::data::Assessment;
pub use hints::HintLedger;
pub(super) use tucker::Tucker;

/// 每回合只有一次行动，行动结果保留到 End 结算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnOutcome {
    Pending,
    Ready,
    Training { ordinary: Option<u8> },
    Rest,
    CampOuting,
    Outing,
    Injury { train: usize, severe: bool },
    Race(Entry),
    Settled,
}

impl IslandGame {
    pub(super) fn before_panel(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        self.begin_tucker(day, rng)?;
        if self.progress_mut()?.begin(day)? {
            self.award_support_hint(rng)?;
        }
        Ok(())
    }

    pub(super) fn end_events(&mut self, day: u8, rng: &mut impl Rng) -> Result<()> {
        self.after_action(rng)?;
        if self.progress_mut()?.end(day)? {
            self.award_support_hint(rng)?;
        }
        for slot in std::mem::take(&mut self.pending_hints) {
            self.award_training_hint(slot, rng)?;
        }
        self.finish_tucker_training(rng)?;
        match day {
            49 => self
                .base
                .unresolved_events
                .push(Data::get()?.system_event("ticket")?.clone()),
            65 if self.base.friend.card_id.is_some() => self.add_skill_hint(20046, 2, 1)?,
            78 => {
                ensure!(self.race_entered(), "T78 缺少决赛");
                self.scenario_ending()?;
                self.finish_tucker()?;
                self.base
                    .unresolved_events
                    .push(Data::get()?.system_event("ending")?.clone());
            }
            _ => {}
        }
        self.check_race_deadline(day)
    }

    pub(super) fn review_events(&mut self, rng: &mut impl Rng) -> Result<Assessment> {
        let assessment = self.progress_mut()?.review()?;
        let (period, result) = (assessment.period, assessment.result);
        let great = result == 2;
        let uma = &mut self.base.uma;
        uma.vital = (uma.vital + i32::from(assessment.recovery)).min(uma.max_vital);
        self.review_bonus(period, great)?;
        self.award_support_hint(rng)?;
        if great {
            self.great_reviews += 1;
            if matches!(period, 2 | 4) {
                self.review_levels += 1;
            }
        }
        Ok(assessment)
    }

    // 只含固定部分。支援卡灵感和理事长牵绊各走自己的入口。
    fn review_bonus(&mut self, period: u8, great: bool) -> Result<()> {
        let rewards = if great {
            [(10, 60), (15, 120), (20, 150), (25, 200), (35, 300)]
        } else {
            [(5, 30), (10, 60), (15, 75), (20, 100), (25, 150)]
        };
        let index = period.checked_sub(1).context("评价从第一期开始")?;
        let &(s, pt) = rewards.get(usize::from(index)).context("评价期次越界")?;
        self.award_stats([s, s, s, s, s, pt])?;
        if period == 5 {
            let (rarity, level) = if great { (2, 1) } else { (1, 2) };
            self.add_skill_hint(20051, rarity, level)?;
        }
        Ok(())
    }

    fn scenario_ending(&mut self) -> Result<()> {
        ensure!(
            self.progress()?.last_result().is_some_and(|v| v.0 == 5),
            "缺少第五次评价"
        );
        if self.great_reviews == 5 {
            self.award_stats([55, 55, 55, 55, 55, 540])?;
            self.add_skill_hint(21036, 2, 1)
        } else {
            self.award_stats([45, 45, 45, 45, 45, 420])?;
            self.add_skill_hint(21036, 1, 3)
        }
    }

    pub(super) fn race_entered(&self) -> bool {
        matches!(self.outcome, TurnOutcome::Race(_))
    }

    pub(super) fn enter_race(&mut self, action: &Action) -> Result<()> {
        let day = self.day()?;
        let entry = self.prepare_entry(day, action)?;
        self.record_action(day, 0, false)?;
        self.outcome = TurnOutcome::Race(entry);
        Ok(())
    }

    pub(super) fn queue_recovery(&mut self, action: &Action) -> Result<()> {
        let pending = match action {
            Action::Rest => TurnOutcome::Rest,
            Action::CampOuting => TurnOutcome::CampOuting,
            Action::Outing => TurnOutcome::Outing,
            _ => bail!("不是休息或外出指令"),
        };
        self.record_action(self.day()?, 0, false)?;
        self.outcome = pending;
        Ok(())
    }

    pub(super) fn note_training(&mut self, action: &Action) -> Result<()> {
        let ordinary = match *action {
            Action::Train(axis @ 0..=4) if !super::schedule::camp(self.day()?) => Some(axis),
            Action::Train(0..=4) | Action::IslandTrain => None,
            _ => bail!("成功训练来源无效"),
        };
        self.outcome = TurnOutcome::Training { ordinary };
        Ok(())
    }

    /// 失败率以行动前面板为准。智力失败的体力收益已在行动本身处理。
    pub(super) fn queue_training_failure(&mut self, action: &Action, rate: u8) -> Result<()> {
        let Action::Train(slot @ 0..=4) = action else {
            bail!("失败训练格无效");
        };
        if *slot != 4 {
            self.outcome = TurnOutcome::Injury {
                train: usize::from(*slot),
                severe: rate >= 30,
            };
        }
        Ok(())
    }

    fn after_action(&mut self, rng: &mut impl Rng) -> Result<()> {
        match self.outcome {
            TurnOutcome::Rest => BaseAction::do_sleep(&mut self.base, rng)?,
            TurnOutcome::Outing => BaseAction::do_normal_outing(&mut self.base, rng)?,
            TurnOutcome::CampOuting => {
                let uma = &mut self.base.uma;
                uma.vital = (uma.vital + 40).min(uma.max_vital);
                uma.add_motivation(1);
            }
            TurnOutcome::Race(entry) => self.finish_race(entry)?,
            TurnOutcome::Injury { train, severe } => {
                let uma = &mut self.base.uma;
                let mut losses = [0; 5];
                *losses.get_mut(train).context("失败训练格越界")? = if severe { 10 } else { 5 };
                if severe {
                    for index in rand::seq::index::sample(rng, 5, 2).iter() {
                        losses[index] += 10;
                    }
                    uma.vital = (uma.vital + 10).min(uma.max_vital);
                    if uma.flags.lucky_count > 0 {
                        uma.flags.lucky_count -= 1;
                    } else {
                        uma.flags.bad_trainer = true;
                        uma.flags.ill.insert(Ill::BAD_TRAINER);
                    }
                }
                for (i, loss) in losses.into_iter().enumerate() {
                    uma.five_status[i] = apply_layer(uma.five_status[i], uma.five_status_limit[i], -loss)?;
                }
                uma.add_motivation(if severe { -2 } else { -1 });
            }
            TurnOutcome::Training { ordinary: Some(axis) } => {
                let data = Data::get()?;
                if rng.random_bool(data.event_prob("extra_train")?) {
                    let mut event = data.system_event("extra_train")?.clone();
                    event.person_index = self.person_index_of_type(PersonType::Yayoi).map(|slot| slot as i32);
                    let choice = event
                        .choices
                        .first_mut()
                        .and_then(|group| group.first_mut())
                        .context("缺少加练选项")?;
                    choice.value.status_pt[usize::from(axis)] = 5;
                    self.base.unresolved_events.push(event);
                }
            }
            TurnOutcome::Ready | TurnOutcome::Training { ordinary: None } => {}
            _ => bail!("行动结果未就绪或已结算"),
        }
        Ok(())
    }
}

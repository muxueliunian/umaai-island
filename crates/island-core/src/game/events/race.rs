//! 报名时估计名次和粉丝，比赛后按该名次发放赛事奖励。发展 Pt 由剧本单独结算。

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use umaai_core::RaceMask;
use umasim::game::{Game, PersonType};

use super::IslandGame;
use crate::game::racing::Entry;
use crate::game::schedule::Schedule;
use crate::game::{RaceGoal, RaceRecord};

#[cfg(test)]
mod tests;

impl IslandGame {
    pub(super) fn finish_race(&mut self, entry: Entry) -> Result<()> {
        let day = self.day()?;
        if entry.schedule == Schedule::Final {
            for prior in [74, 76].into_iter().filter(|&prior| prior < day) {
                ensure!(
                    self.race_history()
                        .iter()
                        .any(|r| r.day == prior && r.goal == RaceGoal::Met),
                    "T{day} 缺少前序 T{prior} 的晋级赛果"
                );
            }
        }
        let development = self.race_development(day, entry.schedule)?;
        let fans = self
            .fans
            .unwrap_or_default()
            .checked_add(entry.fans)
            .context("粉丝总数溢出")?;
        let optional = matches!(entry.schedule, Schedule::Required | Schedule::Optional);
        self.queue_race_prize(entry, optional)?;
        if optional
            && let [.., earlier, previous] = self.race_history()
            && earlier.day + 2 == day
            && previous.day + 1 == day
        {
            let uma = &mut self.base.uma;
            uma.add_motivation(-1);
            uma.vital = (uma.vital - 15).max(0);
        }
        if entry.schedule == Schedule::Target
            && let Some(chair) = self.person_index_of_type(PersonType::Yayoi)
        {
            self.base.add_friendship(&mut self.persons, chair, 4);
        }
        self.progress_mut()?.credit_event(day, development)?;
        self.record_race(RaceRecord {
            day,
            program_id: entry.program.id,
            grade: entry.program.grade,
            rank: entry.rank,
            fans,
            development,
            goal: if optional { RaceGoal::NotRequired } else { RaceGoal::Met },
        })
    }

    // 分支赛程和粉丝门槛可能改变引擎默认的比赛类别与最高档位，仅覆盖实际报名的当天。
    fn queue_race_prize(&mut self, entry: Entry, optional: bool) -> Result<()> {
        let turn = self.base.turn;
        if optional {
            let tier = i32::from(entry.program.tier().context("自选赛没有奖励档位")?);
            if self.base.race_grade() != Some(tier) {
                *Arc::make_mut(&mut self.base.race_grades)
                    .get_mut(usize::try_from(turn)?)
                    .context("自选赛日期越界")? = tier;
            }
            if self.base.uma.is_race_turn(turn) {
                let bit = RaceMask::from_turns(&[turn])?;
                self.base.uma.career_races = RaceMask::from_bits(self.base.uma.career_races.bits() & !bit.bits());
            }
        } else if !self.base.uma.is_race_turn(turn) {
            self.base.uma.career_races.insert_turn(turn)?;
        }
        let scale = entry.prize_scale(self.base.uma.race_bonus);
        self.base.push_race_event(scale, 1.0)
    }
}

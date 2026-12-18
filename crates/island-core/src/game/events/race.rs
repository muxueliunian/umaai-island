//! 赛果按头名模拟。引擎发放赛事奖励，剧本记录节目、发展 Pt 和预计粉丝。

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

// 赛历没有逐场头名粉丝和卡组粉丝加成。按等级估计基础值，以 1.6 倍合并卡面和波动。
fn expected_fans(day: u8, grade: u16) -> u32 {
    let base = match (day, grade) {
        (74, _) => 7000,
        (76, _) => 10000,
        (78, _) => 30000,
        (_, 900) => 700,
        (1..=24, 100) => 6500,
        (_, 100) => 10500,
        (_, 200) => 5400,
        (_, 300) => 3600,
        _ => 1800,
    };
    base * 16 / 10
}

impl IslandGame {
    /// 查询本服赛事按头名估算的新增粉丝数。回合从 1 开始，不校验报名资格或实际名次。
    pub fn race_fans_preview(&self, turn: u8, program_id: u32) -> Result<u32> {
        ensure!((1..=78).contains(&turn), "比赛回合越界");
        Ok(expected_fans(turn, self.program(program_id)?.grade))
    }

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
            .checked_add(expected_fans(day, entry.program.grade))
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
        self.progress_mut()?.credit_race(day, development)?;
        self.record_race(RaceRecord {
            day,
            program_id: entry.program.id,
            grade: entry.program.grade,
            rank: 1,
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
        let scale = f64::from(100 + self.base.uma.race_bonus) / 100.0;
        self.base.push_race_event(scale, 1.0)
    }
}

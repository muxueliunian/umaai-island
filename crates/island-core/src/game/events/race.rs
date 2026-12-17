//! 赛事在实际赛果到达后才结算。首笔奖励、随后剧情和发展 Pt 分开处理。

use anyhow::{Context, Result, ensure};

use super::{IslandGame, RaceResult};
use crate::game::RaceRecord;
use crate::game::racing::Entry;

#[cfg(test)]
mod receipts;
#[cfg(test)]
mod tests;

impl IslandGame {
    pub(super) fn finish_race(&mut self, entry: Entry, result: RaceResult) -> Result<()> {
        let record = RaceRecord {
            day: self.day()?,
            program_id: result.program_id,
            grade: self.program(result.program_id)?.grade,
            rank: result.rank,
            fans: result.fans,
            development: result.development,
            goal: result.goal,
        };
        self.validate_finish(entry, &record)?;
        self.apply_effects(&result.effects)?;
        self.record_race(record);
        Ok(())
    }

    pub(super) fn credit_finish(&mut self, day: u8) -> Result<()> {
        let race = self.last_race().copied().context("缺少已结算的比赛")?;
        ensure!(race.day == day, "赛后发展 Pt 回合错误");
        self.progress_mut()?.credit_race(day, race.development)
    }
}

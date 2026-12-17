//! 指定台服卡组的固定赛程实验。只计算已获报名资格时的条件胜利，不生成胜率。

mod route;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use rand::seq::index;
use serde::{Deserialize, Serialize};
use umaai::Config;
use umasim::game::PersonType;

use super::{Experiment, IslandData, IslandGame};
use crate::game::racing::Entry;
use crate::game::schedule::Schedule;
use crate::game::{EventEffects, RaceGoal, RaceRecord, RaceResult};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Finish {
    WinWithoutRetry,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Deserialize, Serialize)]
enum Scale {
    #[serde(rename = "1.00")]
    Base,
    #[serde(rename = "1.11")]
    Upper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Assumptions {
    finish: Finish,
    fan_scale: Scale,
    // 赛道由调用者在开局前指定。不能从实录赛果推断平票规则。
    ura: [u32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Prize {
    attributes: usize,
    each: i32,
    skill_pt: i32,
}

impl Prize {
    fn new(day: u8, grade: u16, bonus: u16) -> Result<Self> {
        // URA 在主表同为 100，必须比普通 G1 先分类。
        let (attributes, amount, pt) = match (day, grade) {
            (74, 100) => (5, 10, 40),
            (76, 100) => (5, 10, 60),
            (78, 100) => (5, 10, 80),
            (1..=72, 100) => (5, 3, 45),
            (1..=72, 200 | 300) => (4, 3, 35),
            (1..=72, 400 | 700) | (12, 900) => (3, 3, 30),
            _ => bail!("T{day} 等级 {grade} 缺少固定赛奖励"),
        };
        let gain = |value: i32| value * (100 + i32::from(bonus)) / 100;
        Ok(Self {
            attributes,
            each: gain(amount),
            skill_pt: gain(pt),
        })
    }

    fn draw(self, rng: &mut impl Rng) -> [i32; 6] {
        let mut stats = [self.each; 6];
        if self.attributes < 5 {
            stats.fill(0);
            for axis in index::sample(rng, 5, self.attributes) {
                stats[axis] = self.each;
            }
        }
        stats[5] = self.skill_pt;
        stats
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Race {
    day: u8,
    program_id: u32,
    grade: u16,
    need_fans: u32,
    winner_fans: u32,
    prize: Prize,
}

impl Race {
    fn fans_after(self, before: u32, bonus: u16, scale: Scale) -> Result<u32> {
        ensure!(before >= self.need_fans, "T{} 粉丝不足，不可套用条件胜利", self.day);
        let factor = match scale {
            Scale::Base => 100,
            Scale::Upper => 111,
        };
        // 两项乘法都在整数域完成，最后只截一次。
        let gain = u64::from(self.winner_fans) * (100 + u64::from(bonus)) * factor / 10000;
        before.checked_add(u32::try_from(gain)?).context("赛后粉丝溢出")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Season {
    assumption: Assumptions,
    race_bonus: u16,
    fan_bonus: u16,
    route: Vec<Race>,
}

impl Season {
    fn entry(&self, day: u8, entry: Entry, previous: &[RaceRecord]) -> Result<Race> {
        let (settled, remaining) = self
            .route
            .split_at_checked(previous.len())
            .context("赛果数量超过本次赛程")?;
        let target = *remaining.first().context("固定赛程已结束")?;
        ensure!(day == target.day, "T{day} 缺少前序赛果或超出固定赛程");
        ensure!(
            matches!(
                (entry.schedule, day),
                (Schedule::Target, 1..=72) | (Schedule::Final, 74 | 76 | 78)
            ),
            "实验胜利仅限固定目标及 URA"
        );
        ensure!(
            previous.iter().zip(settled).all(|(record, expected)| {
                record.day == expected.day
                    && record.program_id == expected.program_id
                    && record.rank == 1
                    && record.goal == RaceGoal::Met
            }),
            "当前实验要求此前的固定目标与 URA 均已实际结算为第一名"
        );
        ensure!(
            entry.fans.context("实验缺少赛前粉丝数")? >= target.need_fans,
            "未达到报名粉丝要求"
        );
        Ok(target)
    }

    fn compare(&self, opening: u32, scale: Scale) -> Result<Projection> {
        let mut before = opening;
        let mut rows = Vec::new();
        let mut skill_pt = 0;
        for race in &self.route {
            let eligible = before >= race.need_fans;
            let after = eligible
                .then(|| race.fans_after(before, self.fan_bonus, scale))
                .transpose()?;
            rows.push(ProjectedRace {
                race: *race,
                before,
                eligible,
                after,
            });
            let Some(fans) = after else { break };
            before = fans;
            skill_pt += race.prize.skill_pt;
        }
        Ok(Projection {
            fan_scale: scale,
            completed: rows.len() == self.route.len() && rows.last().is_some_and(|r| r.eligible),
            races: rows,
            fans: before,
            skill_pt,
        })
    }
}

/// 固定赛程及 URA 的条件胜利对照。只累计首笔技能 Pt 与比赛粉丝，不包含独立剧情、发展 Pt 或育成评分。
#[derive(Debug, Serialize)]
pub struct RaceComparison {
    finish: Finish,
    race_bonus: u16,
    fan_bonus: u16,
    opening_fans: u32,
    projections: [Projection; 2],
}

#[derive(Debug, Serialize)]
struct Projection {
    fan_scale: Scale,
    completed: bool,
    races: Vec<ProjectedRace>,
    fans: u32,
    skill_pt: i32,
}

#[derive(Debug, Serialize)]
struct ProjectedRace {
    #[serde(flatten)]
    race: Race,
    before: u32,
    eligible: bool,
    after: Option<u32>,
}

impl Experiment {
    /// 从局前配置独立核对两个粉丝倍率下的逐场报名门槛。任一档首次不满足时，该档止于未入场的赛前。
    pub fn compare_races(self, config: &Config, data: Arc<IslandData>) -> Result<RaceComparison> {
        let opening_fans = self.opening_fans;
        let game = self.start(config, data)?;
        let season = game.season()?;
        Ok(RaceComparison {
            finish: season.assumption.finish,
            race_bonus: season.race_bonus,
            fan_bonus: season.fan_bonus,
            opening_fans,
            projections: [
                season.compare(opening_fans, Scale::Base)?,
                season.compare(opening_fans, Scale::Upper)?,
            ],
        })
    }
}

impl IslandGame {
    fn season(&self) -> Result<&Season> {
        self.experiment
            .as_ref()
            .and_then(|trial| trial.races.as_deref())
            .context("缺少显式 races 条件胜利情景")
    }

    pub(in crate::game::events) fn check_experiment_entry(&self, day: u8, entry: Entry) -> Result<()> {
        self.season()?.entry(day, entry, self.race_history())?;
        Ok(())
    }

    pub(in crate::game::events::experiment) fn experiment_victory(
        &self,
        day: u8,
        entry: Entry,
        rng: &mut impl Rng,
    ) -> Result<RaceResult> {
        let season = self.season()?;
        let race = season.entry(day, entry, self.race_history())?;
        let fans = race.fans_after(
            entry.fans.context("缺少赛前粉丝")?,
            season.fan_bonus,
            season.assumption.fan_scale,
        )?;
        let mut effects = EventEffects {
            stats: race.prize.draw(rng),
            ..Default::default()
        };
        if entry.schedule == Schedule::Target {
            // 台服十次固定赛实结为 +4。URA 三轮实录已满，未据此推断未满时的追加奖励。
            let index = self
                .persons
                .iter()
                .position(|p| p.person_type == PersonType::Yayoi)
                .context("缺少理事长")?;
            let bond = self.persons.get(index).context("理事长槽位无效")?.friendship;
            effects.bonds.push((index, 4.min(100 - bond)));
        }
        Ok(RaceResult {
            program_id: race.program_id,
            rank: 1,
            goal: RaceGoal::Met,
            fans,
            effects,
            development: self.race_development(day, entry.schedule)?,
        })
    }
}

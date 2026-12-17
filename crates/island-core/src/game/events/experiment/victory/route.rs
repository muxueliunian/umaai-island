//! 在开局验证整套假设。每一个候选均须与当前台服路线匹配，不能按实录的将来赛程选道。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;

use super::{Assumptions, IslandGame, Prize, Race, Season};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Master {
    uma: u32,
    cards: [Card; 6],
    programs: Vec<Program>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Card {
    code: u32,
    level: u32,
    race: u16,
    fans: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    day: u8,
    id: u32,
    winner_fans: u32,
}

struct Bonuses {
    race: u16,
    fans: u16,
}

impl IslandGame {
    fn check_race_bonuses(&self, master: &Master) -> Result<Bonuses> {
        let mut bonus = Bonuses { race: 0, fans: 0 };
        ensure!(master.cards.len() == self.base.deck.len(), "赛奖卡组长度不符");
        for (row, card) in master.cards.iter().zip(&self.base.deck) {
            ensure!(
                row.code == card.card_id * 10 + card.rank
                    && row.level == 15 + (card.data.rarity + card.rank) * 5
                    && i32::from(row.race) == card.card_value().saihou,
                "卡组与台服赛后表不符，卡号 {}",
                card.card_id
            );
            bonus.race = bonus.race.checked_add(row.race).context("赛后加成溢出")?;
            bonus.fans = bonus.fans.checked_add(row.fans).context("粉丝加成溢出")?;
        }
        // 30019 的赛后固有已计入卡面，用引擎建局结果复核，不能再加一次。
        ensure!(i32::from(bonus.race) == self.base.uma.race_bonus, "卡面赛后加成不一致");
        Ok(bonus)
    }

    fn assemble_route(&self, master: &Master, assumption: Assumptions) -> Result<Season> {
        ensure!(
            self.taiwan_training && master.uma == 102902 && self.base.uma.uma_id == master.uma,
            "仅支持台服 102902 固定赛程"
        );
        let bonus = self.check_race_bonuses(master)?;
        let mut winners = BTreeMap::new();
        for row in &master.programs {
            ensure!(
                row.winner_fans > 0 && winners.insert((row.day, row.id), row.winner_fans).is_none(),
                "T{} 头名粉丝缺失或节目重复",
                row.day
            );
        }
        let mut route = Vec::new();
        for day in 1..=78 {
            let ids = self.fixed_programs(day)?;
            if ids.is_empty() {
                continue;
            }
            let chosen = match day {
                74 | 76 | 78 => {
                    ensure!(ids.len() == 41, "T{day} URA 候选数变化");
                    assumption.ura[usize::from((day - 74) / 2)]
                }
                _ => {
                    ensure!(ids.len() == 1 && day <= 72, "T{day} 不能推断目标赛分支");
                    *ids.first().context("固定目标赛缺失")?
                }
            };
            ensure!(ids.contains(&chosen), "T{day} 指定节目 {chosen} 不属于该轮目标");
            for id in ids {
                let winner_fans = winners
                    .remove(&(day, id))
                    .with_context(|| format!("T{day} 缺少节目 {id} 的头名粉丝"))?;
                let race = self.program(id)?;
                let prize = Prize::new(day, race.grade, bonus.race)?;
                if id != chosen {
                    continue;
                }
                route.push(Race {
                    day,
                    program_id: id,
                    grade: race.grade,
                    need_fans: race.need_fans,
                    winner_fans,
                    prize,
                });
            }
        }
        ensure!(winners.is_empty() && route.len() == 13, "台服目标列表与赛奖表不一致");
        Ok(Season {
            assumption,
            race_bonus: bonus.race,
            fan_bonus: bonus.fans,
            route,
        })
    }

    pub(in crate::game::events::experiment) fn prepare_season(&self, assumption: Assumptions) -> Result<Season> {
        static MASTER: LazyLock<serde_json::Result<Master>> =
            LazyLock::new(|| serde_json::from_str(include_str!("../../../../../../../data/experiment_races.json")));
        let master = MASTER.as_ref().map_err(|e| anyhow!("台服赛后表解析失败 {e}"))?;
        self.assemble_route(master, assumption)
    }
}

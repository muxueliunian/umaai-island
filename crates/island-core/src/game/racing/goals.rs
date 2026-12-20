//! 无人岛目标赛候选与限期条件。保留主表分支，不推定实际选择。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;

/// 比赛组展开后的一场候选。资产中按下列字段顺序存为数组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    /// 实际赛事的 single_mode_program.id。
    pub program: u32,
    /// 达标所需的最差名次，0 表示参赛即达标。
    pub max_rank: u16,
    /// 主表的分支类型。非零时即使只有一个候选，也需核实该分支是否生效。
    pub determine_race: u8,
    /// 主表的 determine_race_flag，部分分支为 0。
    pub flag: u32,
    /// 该角色路线中的目标序号（sort_id）。同一目标允许在不同回合有候选。
    pub order: u8,
}

/// 当天到期的条件。与同日的条件性目标赛分别查询。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Deadline {
    /// 累计粉丝数下限。
    Fans(u32),
    /// 指定等级与名次的比赛场数要求，等级沿用主表原值。
    Races { grade: u16, max_rank: u16, count: u16 },
    /// 主表条件 12，无法从比赛和粉丝数推定成败。
    Special,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    targets: BTreeMap<u8, Vec<Target>>,
    deadlines: BTreeMap<u8, Deadline>,
    ura_order: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tables {
    jp: BTreeMap<u32, u32>,
    tw: BTreeMap<u32, u32>,
    finals: BTreeMap<u8, Route>,
    routes: BTreeMap<u32, Route>,
}

static TABLES: LazyLock<serde_json::Result<Tables>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../../data/race_goals.json")));

pub(super) fn taiwan_chara(uma: u32) -> Result<u32> {
    let tables = TABLES.as_ref().map_err(|err| anyhow!("解析目标赛表失败：{err}"))?;
    tables
        .tw
        .get(&uma)
        .copied()
        .with_context(|| format!("台服没有衣装 {uma} 的目标赛记录"))
}

fn route(taiwan: bool, uma: u32, day: u8) -> Result<&'static Route> {
    ensure!((1..=78).contains(&day), "目标赛回合 T{day} 越界");
    let tables = TABLES.as_ref().map_err(|err| anyhow!("解析目标赛表失败：{err}"))?;
    let (region, cards) = if taiwan {
        ("台服", &tables.tw)
    } else {
        ("日服", &tables.jp)
    };
    let chara = cards
        .get(&uma)
        .with_context(|| format!("{region}没有衣装 {uma} 的目标赛记录"))?;
    let career = tables
        .routes
        .get(chara)
        .with_context(|| format!("{region}角色 {chara} 缺少目标路线"))?;
    if day <= 72 {
        return Ok(career);
    }
    tables
        .finals
        .get(&career.ura_order)
        .with_context(|| format!("{region}角色 {chara} 缺少 URA 目标"))
}

/// 以完整衣装号查询 T1–78 的目标赛和 URA 候选。无目标时返回空切片，服别缺少该衣装时报错。
pub(super) fn targets(taiwan: bool, uma: u32, day: u8) -> Result<&'static [Target]> {
    let races = route(taiwan, uma, day)?.targets.get(&day);
    Ok(races.map_or(&[], Vec::as_slice))
}

/// 以完整衣装号查询 T1–78 当天到期的条件，服别缺少该衣装时报错。
pub(super) fn deadline(taiwan: bool, uma: u32, day: u8) -> Result<Option<Deadline>> {
    Ok(route(taiwan, uma, day)?.deadlines.get(&day).copied())
}

/// 读取截至下一场固定目标赛的粉丝要求，包含目标日的限期。同日多场取最低报名门槛。
pub(super) fn fan_requirement(
    taiwan: bool,
    uma: u32,
    today: u8,
    program_minimum: impl Fn(u32) -> Result<u32>,
) -> Result<u32> {
    if today > 72 {
        return Ok(0);
    }
    route(taiwan, uma, today)?.fan_requirement(today, program_minimum)
}

impl Route {
    fn fan_requirement(&self, today: u8, program_minimum: impl Fn(u32) -> Result<u32>) -> Result<u32> {
        let next = self
            .targets
            .range(today..=72)
            .find(|(_, targets)| targets.iter().any(|t| t.determine_race == 0));
        let end = next.map_or(72, |(&day, _)| day);
        let mut required = 0;
        for (_, deadline) in self.deadlines.range(today..=end) {
            if let Deadline::Fans(count) = *deadline {
                required = required.max(count);
            }
        }
        if let Some((_, targets)) = next {
            let mut minimum = u32::MAX;
            for target in targets.iter().filter(|t| t.determine_race == 0) {
                minimum = minimum.min(program_minimum(target.program)?);
            }
            required = required.max(minimum);
        }
        Ok(required)
    }
}

#[cfg(test)]
mod tests;

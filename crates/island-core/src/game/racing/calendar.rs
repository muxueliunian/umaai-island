//! 两服主表的衣装适性与赛历。自选等级表和逐场查询共用同一套日期判定。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use umaai_core::race_grades::RACE_TABLE_LEN;

/// 单人育成主表中的一场比赛。场地与距离下标对应衣装适性数组。
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RaceProgram {
    /// 单人育成赛事编号，即 single_mode_program.id。
    pub id: u32,
    /// 主表 race.grade 原值。
    pub grade: u16,
    /// 主表要求的最低粉丝数。
    pub need_fans: u32,
    /// 主表 race.entry_num 记载的出赛人数上限。
    pub field_size: u16,
    /// 场地，0 为草地，1 为泥地。
    pub ground: u8,
    /// 距离分类，0 至 3 依次为短、英里、中、长。
    pub distance: u8,
    permission: u8,
    // 年内半月序号，1 月上半为 1，12 月下半为 24。
    slot: u8,
    /// 本场头名的基础粉丝数，尚未计入卡组加成和波动。
    pub base_fans: u32,
    // 主表第 3、4、9 名的实际粉丝数。
    placed_fans: [u32; 3],
}

impl RaceProgram {
    /// 按主表等级换算 G1、G2、G3、公开赛四档，Pre-OP 并入公开赛。
    /// 未胜利、出道和无对应档位的特殊比赛返回空。
    pub fn tier(&self) -> Option<u8> {
        match self.grade {
            100 => Some(1),
            200 => Some(2),
            300 => Some(3),
            400 | 700 => Some(4),
            _ => None,
        }
    }

    /// 判断该赛是否属于游戏回合 T1–72 的自选日历候选。
    /// 只检查年龄、月份、半月和等级。实际参赛还受剧本、角色与粉丝等条件限制。
    pub fn eligible_day(&self, day: u8) -> bool {
        self.matches_day(day) && self.tier().is_some()
    }

    fn matches_day(&self, day: u8) -> bool {
        matches!(
            (day, self.permission),
            (12..=24, 1) | (25..=48, 2 | 3) | (49..=72, 3 | 4)
        ) && (day - 1) % 24 + 1 == self.slot
    }

    fn aptitude(&self, ground: [u8; 2], distance: [u8; 4]) -> u8 {
        ground[usize::from(self.ground)].min(distance[usize::from(self.distance)])
    }

    pub(super) fn placement(&self, ground: [u8; 2], distance: [u8; 4]) -> (u16, u32) {
        match self.aptitude(ground, distance) {
            6.. => (1, self.base_fans),
            5 => (3, self.placed_fans[0]),
            4 => (4, self.placed_fans[1]),
            _ => (9, self.placed_fans[2]),
        }
    }

    // 场地和距离在载入时校验。档位编号越小等级越高，调用方只能限制可报的最高等级。
    pub(super) fn permitted_tier(&self, ground: [u8; 2], distance: [u8; 4], min: u8, ceiling: i32) -> Option<i32> {
        let tier = i32::from(self.tier()?);
        (ceiling > 0 && tier >= ceiling && self.aptitude(ground, distance) >= min).then_some(tier)
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Aptitude {
    uma: u32,
    ground: [u8; 2],
    distance: [u8; 4],
}

// 紧凑数组的字段顺序见 scripts/export_race_calendar.py。shared 只含两服均有且逐项一致的记录。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rows {
    aptitudes: Vec<Aptitude>,
    programs: Vec<RaceProgram>,
}

struct Calendar {
    aptitudes: BTreeMap<u32, Aptitude>,
    programs: Vec<RaceProgram>,
    optional: [Vec<RaceProgram>; RACE_TABLE_LEN],
}

impl Calendar {
    fn build(shared: &Rows, region: Rows) -> Result<Self> {
        let mut aptitudes = BTreeMap::new();
        for row in shared.aptitudes.iter().copied().chain(region.aptitudes) {
            ensure!(
                row.uma > 0 && valid_scores(row.ground, row.distance),
                "衣装 {} 适性无效",
                row.uma
            );
            ensure!(aptitudes.insert(row.uma, row).is_none(), "衣装 {} 的适性重复", row.uma);
        }
        let mut programs = region.programs;
        programs.extend_from_slice(&shared.programs);
        programs.sort_unstable_by_key(|race| race.id);
        let mut optional: [Vec<RaceProgram>; RACE_TABLE_LEN] = std::array::from_fn(|_| Vec::new());
        let mut previous = 0;
        for race in &programs {
            ensure!(race.id > previous, "赛事编号 {} 无效或重复", race.id);
            previous = race.id;
            let [third, fourth, ninth] = race.placed_fans;
            ensure!(
                race.base_fans >= third && third >= fourth && fourth >= ninth && ninth > 0,
                "赛事 {} 的名次粉丝数无效",
                race.id
            );
            ensure!(
                race.field_size > 0 && (1..=9).contains(&race.permission) && (1..=24).contains(&race.slot),
                "赛事 {} 的参赛人数或日期无效",
                race.id
            );
            ensure!(
                race.ground < 2 && race.distance < 4,
                "赛事 {} 的场地或距离分类越界",
                race.id
            );
            if race.tier().is_none() {
                ensure!(matches!(race.grade, 800 | 900 | 1000), "赛事 {} 等级无效", race.id);
                continue;
            }
            for (turn, candidates) in optional.iter_mut().enumerate() {
                if race.eligible_day(u8::try_from(turn + 1)?) {
                    candidates.push(*race);
                }
            }
        }
        Ok(Self { aptitudes, programs, optional })
    }
}

fn valid_scores(ground: [u8; 2], distance: [u8; 4]) -> bool {
    ground.into_iter().chain(distance).all(|score| (1..=8).contains(&score))
}

fn calendar(taiwan: bool) -> Result<&'static Calendar> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Asset {
        shared: Rows,
        jp: Rows,
        tw: Rows,
    }

    static TABLES: LazyLock<Result<(Calendar, Calendar)>> = LazyLock::new(|| {
        let asset: Asset = serde_json::from_str(include_str!("../../../../../data/race_calendar.json"))?;
        Ok((
            Calendar::build(&asset.shared, asset.jp)?,
            Calendar::build(&asset.shared, asset.tw)?,
        ))
    });
    let (jp, tw) = TABLES.as_ref().map_err(|err| anyhow!("赛历资产无效：{err:#}"))?;
    Ok(if taiwan { tw } else { jp })
}

/// 按所属服务器和单人育成赛事编号查询，缺失时报错。
pub(super) fn program(taiwan: bool, id: u32) -> Result<RaceProgram> {
    let rows = programs(taiwan)?;
    rows.binary_search_by_key(&id, |race| race.id)
        .ok()
        .and_then(|index| rows.get(index))
        .copied()
        .with_context(|| format!("当前服务器没有赛事 {id}"))
}

/// 按编号升序返回当前服主表的全部单人育成比赛，含无法自选的比赛。
pub(super) fn programs(taiwan: bool) -> Result<&'static [RaceProgram]> {
    Ok(&calendar(taiwan)?.programs)
}

pub(super) fn optional(taiwan: bool, day: u8) -> Result<&'static [RaceProgram]> {
    let index = usize::from(day.checked_sub(1).context("赛历从 T1 开始")?);
    Ok(calendar(taiwan)?.optional.get(index).context("自选赛日期越界")?)
}

/// 返回指定衣装的草地、泥地及短、英里、中、长适性，1 至 8 对应 G 至 S。
pub(super) fn aptitudes(taiwan: bool, uma: u32) -> Result<([u8; 2], [u8; 4])> {
    let row = calendar(taiwan)?
        .aptitudes
        .get(&uma)
        .with_context(|| format!("当前服务器缺少衣装 {uma} 的适性"))?;
    Ok((row.ground, row.distance))
}

/// 按实际赛历逐场取交集，避免将没有对应场次的上限档误当作当天的最高可报等级。
pub(super) fn filtered_grades(
    taiwan: bool,
    ground: [u8; 2],
    distance: [u8; 4],
    min: u8,
    ceilings: &[i32],
) -> Result<Vec<i32>> {
    ensure!(
        valid_scores(ground, distance) && (1..=8).contains(&min),
        "适性及最低档须为 1 至 8"
    );
    let ceilings = ceilings.get(..RACE_TABLE_LEN).context("自选赛等级表不足 72 项")?;
    Ok(calendar(taiwan)?
        .optional
        .iter()
        .zip(ceilings)
        .map(|(races, &ceiling)| {
            races
                .iter()
                .filter_map(|race| race.permitted_tier(ground, distance, min, ceiling))
                .min()
                .unwrap_or(0)
        })
        .collect())
}

#[cfg(test)]
mod tests;

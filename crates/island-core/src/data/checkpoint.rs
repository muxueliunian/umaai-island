//! 评价会的持续加成与发展 Pt 溢出回复。

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

/// 五期评价会的奖励表。载入时核对两档评价的效果和每期的回复配置。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawCheckpoints")]
pub struct Checkpoints {
    periods: [Period; 5],
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Period {
    good: Bonuses,
    great: Bonuses,
    rate: u16,
    cap: u16,
}

/// 一次评价生效后的百分数加成，不包含即时属性和技能奖励。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bonuses {
    training: u16,
    hint: u16,
    development: Option<u16>,
}

impl Checkpoints {
    fn period(&self, period: u8) -> Result<&Period> {
        period
            .checked_sub(1)
            .and_then(|index| self.periods.get(usize::from(index)))
            .with_context(|| format!("评价会期次应为 1 到 5，收到 {period}"))
    }

    /// 按期次 1–5 和评价档位查询持续加成，1 为好评，2 为大好评。
    pub fn get(&self, period: u8, result_state: u8) -> Result<&Bonuses> {
        let row = self.period(period)?;
        match result_state {
            1 => Ok(&row.good),
            2 => Ok(&row.great),
            _ => bail!("未知评价档位 {result_state}"),
        }
    }

    /// 溢出发展 Pt 乘以回复千分率后向下取整，只按当期奖励上限截断。
    pub fn recovery(&self, period: u8, excess: u32) -> Result<u16> {
        let row = self.period(period)?;
        let amount = u64::from(excess) * u64::from(row.rate) / 1000;
        Ok(amount.min(u64::from(row.cap)) as u16)
    }
}

impl Bonuses {
    /// 普通训练效果提升的百分数。
    pub fn training(&self) -> u16 {
        self.training
    }

    /// 灵感发生率提升的百分数。
    pub fn hint(&self) -> u16 {
        self.hint
    }

    /// 发展 Pt 加成百分数。第五期评价后不再累积发展 Pt，返回 `None`。
    pub fn development(&self) -> Option<u16> {
        self.development
    }

    fn read(rows: &mut impl Iterator<Item = Effect>, period: u8, state: u8) -> Result<Self> {
        let mut take = |kind, target| -> Result<u16> {
            let row = rows.next().context("check_point_eff 缺少评价效果")?;
            ensure!(
                row.key() == (period, state, kind, target),
                "check_point_eff 第 {period} 期档位 {state} 需要 {kind}/{target}，实际为 {:?}",
                row.key()
            );
            ensure!(
                row.effect_value_2 > 0 && row.effect_value_3 == 0 && row.effect_value_4 == 0,
                "check_point_eff 第 {} 行的效果参数无效",
                row.id
            );
            Ok(row.effect_value_2)
        };
        let training = take(200, 0)?;
        ensure!(training == take(200, 1)?, "第 {period} 期档位 {state} 训练加成不一致");
        let development = if period < 5 { Some(take(202, 9)?) } else { None };
        let hint = take(204, 9)?;
        Ok(Self { training, hint, development })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCheckpoints {
    check_point_eff: Vec<Effect>,
    pioneer_pt_bonus: [Recovery; 5],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Effect {
    id: u16,
    check_point_type: u8,
    result_state: u8,
    effect_type: u8,
    effect_value_1: u8,
    effect_value_2: u16,
    effect_value_3: u16,
    effect_value_4: u16,
}

impl Effect {
    fn key(&self) -> (u8, u8, u8, u8) {
        (
            self.check_point_type,
            self.result_state,
            self.effect_type,
            self.effect_value_1,
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recovery {
    id: u16,
    check_point_type: u8,
    group_id: u16,
    pt_rate: u16,
    add_value_max: u16,
}

impl TryFrom<RawCheckpoints> for Checkpoints {
    type Error = anyhow::Error;

    fn try_from(mut raw: RawCheckpoints) -> Result<Self> {
        super::check_ids("check_point_eff", raw.check_point_eff.iter().map(|row| row.id), 38)?;
        super::check_ids("pioneer_pt_bonus", raw.pioneer_pt_bonus.iter().map(|row| row.id), 5)?;
        raw.check_point_eff.sort_unstable_by_key(Effect::key);
        raw.pioneer_pt_bonus.sort_unstable_by_key(|row| row.check_point_type);
        let mut effects = raw.check_point_eff.into_iter();
        let mut periods = Vec::with_capacity(5);
        for (period, row) in (1..=5).zip(raw.pioneer_pt_bonus) {
            ensure!(
                row.check_point_type == period && row.group_id == 10_001 + u16::from(period) * 100,
                "pioneer_pt_bonus 第 {period} 期的回复组不匹配"
            );
            ensure!(
                row.pt_rate > 0 && row.add_value_max > 0,
                "第 {period} 期的回复参数必须为正"
            );
            periods.push(Period {
                good: Bonuses::read(&mut effects, period, 1)?,
                great: Bonuses::read(&mut effects, period, 2)?,
                rate: row.pt_rate,
                cap: row.add_value_max,
            });
        }
        Ok(Self {
            periods: periods.try_into().map_err(|_| anyhow::anyhow!("评价会应有五期"))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IslandData, testing};

    #[test]
    fn bonuses_are_per_result_and_training_is_counted_once() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let table = data.checkpoints();
        let good = table.get(1, 1)?;
        assert_eq!((good.training(), good.hint(), good.development()), (5, 15, Some(3)));
        let great = table.get(5, 2)?;
        assert_eq!((great.training(), great.hint(), great.development()), (60, 120, None));
        for (period, state) in [(0, 1), (6, 2), (1, 0), (2, 3)] {
            assert!(table.get(period, state).is_err());
        }
        Ok(())
    }

    #[test]
    fn recovery_rounds_down_and_caps_without_overflow() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let table = data.checkpoints();
        for (period, excess, amount) in [
            (1, 0, 0),
            (1, 224, 20),
            (3, 589, 25),
            (5, 7, 0),
            (5, 8, 1),
            (5, u32::MAX, 30),
        ] {
            assert_eq!(table.recovery(period, excess)?, amount);
        }
        assert!(table.recovery(0, 1).is_err());
        Ok(())
    }

    #[test]
    fn rejects_inconsistent_rows() -> Result<()> {
        let asset = crate::data::assets()?;
        for (table, field, value) in [
            ("check_point_eff", "effect_value_2", 99),
            ("check_point_eff", "effect_value_1", 1),
            ("check_point_eff", "effect_value_3", 1),
            ("check_point_eff", "result_state", 0),
            ("pioneer_pt_bonus", "group_id", 0),
            ("pioneer_pt_bonus", "pt_rate", 0),
        ] {
            let mut invalid = asset["checkpoints"].clone();
            let row = invalid[table]
                .as_array_mut()
                .context("评价表应为数组")?
                .iter_mut()
                .find(|row| row["id"] == 1)
                .context("缺少行号 1")?;
            row[field] = value.into();
            assert!(
                serde_json::from_value::<Checkpoints>(invalid).is_err(),
                "{table}.{field}"
            );
        }
        Ok(())
    }
}

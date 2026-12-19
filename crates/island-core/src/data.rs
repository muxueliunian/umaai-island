//! 从宿主指定的数据根载入无人岛资产。设施、计划和评价表在载入时完成关联校验。

mod cards;
mod checkpoint;
mod facility;
mod hints;
mod planning;
mod training;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::de::Error;
use serde::{Deserialize, Deserializer};

pub(crate) use cards::CardEffects;
pub use checkpoint::{Bonuses, Checkpoints};
pub use facility::{Facilities, Upgrade};
pub(crate) use hints::{HintPool, HintReward};
pub use planning::{PlanWindow, Plans};
pub use training::{Training, TrainingEffects};

// 评价提交时按旧期目标一次性确定，结果事件才应用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Assessment {
    pub(crate) period: u8,
    pub(crate) result: u8,
    pub(crate) bonuses: Bonuses,
    pub(crate) recovery: u16,
}

// 仅校验 island.json 原有分组。局中一律使用分服卡表。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Passive {
    friendship: u8,
    motivation: u8,
    training: u8,
    #[serde(default)]
    tw_unlock: u8,
    #[serde(default)]
    locked_bonus: [u8; 6],
}

/// 剧本数据根下的资产文件名。
pub const SCENARIO_DATA_FILE: &str = "island.json";

/// 经过校验的无人岛资产。多条搜索分支可以共用同一份数据。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandData {
    /// 游戏协议中的剧本编号。
    #[serde(deserialize_with = "scenario_id")]
    pub scenario_id: u32,
    status_limit_bonus: [u16; 5],
    /// 普通训练五级基础值，依次为速、耐、力、根、智、技能 Pt、体力变化。
    #[serde(deserialize_with = "training_table")]
    pub(crate) training_basic_value: Vec<Vec<[i32; 7]>>,
    facilities: Facilities,
    plans: Plans,
    checkpoints: Checkpoints,
    training: Training,
    #[serde(deserialize_with = "passive_effects")]
    passive_effects: (),
}

impl IslandData {
    /// 从宿主注入的数据根载入 `island.json`。
    pub fn load(root: impl AsRef<Path>) -> Result<Self> {
        let path = root.as_ref().join(SCENARIO_DATA_FILE);
        let text = std::fs::read_to_string(&path).with_context(|| format!("读取剧本数据失败: {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("剧本数据来源: {}", path.display()))
    }

    /// 校验剧本编号、五项训练、设施升级、计划窗口和评价表。
    pub fn parse(text: &str) -> Result<Self> {
        serde_json::from_str(text).context("解析剧本数据失败")
    }

    /// 不含继承的五维上限。主表为显示值的增量，引擎接收未折半的原值。
    pub fn initial_limits(&self) -> [i32; 5] {
        self.status_limit_bonus.map(|extra| 1200 + 2 * i32::from(extra))
    }

    pub(crate) fn ordinary_row(&self, slot: usize, level: usize) -> Result<[i32; 7]> {
        let row = level.checked_sub(1).context("普通训练等级从 1 开始")?;
        self.training_basic_value
            .get(slot)
            .and_then(|rows| rows.get(row))
            .copied()
            .context("训练位置或等级越界")
    }

    pub(crate) fn assessment(&self, period: u8, target: u16, actual: u32) -> Result<Assessment> {
        let target = u32::from(target);
        let result = if actual >= target { 2 } else { 1 };
        self.assessment_by_result(period, result, actual.saturating_sub(target))
    }

    /// 按已确定的评价档位和本次溢出量读取持续效果与即时回复。
    pub(crate) fn assessment_by_result(&self, period: u8, result: u8, excess: u32) -> Result<Assessment> {
        Ok(Assessment {
            period,
            result,
            bonuses: *self.checkpoints.get(period, result)?,
            recovery: self.checkpoints.recovery(period, excess)?,
        })
    }

    /// 按当前六项设施状态和指令查询生效项，多彩档位按不同友情设施的数量选择。
    pub fn effects(&self, states: &[u16; 6], command: u16, friendship_facilities: usize) -> Result<TrainingEffects> {
        self.training.effects(states, command, friendship_facilities)
    }

    /// 只取当前卡组与期次的建设窗口，局面按值保留，提交后不重新推算。
    pub fn planning_window(&self, deck_id: u8, period: u8) -> Result<PlanWindow> {
        self.plans.get(deck_id, period).copied()
    }

    /// 按服别、卡号和突破档读取指定等级的词条。省略等级取该档满级，缺卡或越界时报错。
    pub(crate) fn card_effects(&self, card: u32, rank: u32, level: Option<u8>, taiwan: bool) -> Result<CardEffects> {
        cards::resolve(card, rank, level, taiwan)
    }

    /// 校验六项当前状态与槽位，返回各自可选的直接升级。满级槽位返回空切片。
    pub fn upgrade_options(&self, states: &[u16; 6]) -> Result<[&[Upgrade]; 6]> {
        let mut slots: [&[Upgrade]; 6] = [&[]; 6];
        for (slot, &state) in states.iter().enumerate() {
            ensure!(
                self.facilities.slot(state)? == slot,
                "设施状态 {state} 与槽位 {slot} 不符"
            );
            slots[slot] = self.facilities.upgrades(state)?;
        }
        Ok(slots)
    }

    /// 六种设施的状态与可选升级。
    pub fn facilities(&self) -> &Facilities {
        &self.facilities
    }

    /// 按卡组档位及期次查询建设预算和进度线。
    pub fn plans(&self) -> &Plans {
        &self.plans
    }

    /// 各期评价档位的持续增益与溢出回复。
    pub fn checkpoints(&self) -> &Checkpoints {
        &self.checkpoints
    }
}

fn passive_effects<'de, D: Deserializer<'de>>(source: D) -> Result<(), D::Error> {
    let rows = BTreeMap::<u32, Passive>::deserialize(source)?;
    if rows.is_empty() {
        return Err(D::Error::custom("固有拆分与解锁记录不能为空"));
    }
    for (&id, row) in &rows {
        if !(10000..40000).contains(&id)
            || row.friendship > 100
            || row.training > 100
            || row.motivation > 100
            || row.tw_unlock > 50
            || row.locked_bonus.iter().any(|&v| v > 100)
        {
            return Err(D::Error::custom(format!("卡 {id} 的固有词条无效")));
        }
    }
    Ok(())
}

fn scenario_id<'de, D: Deserializer<'de>>(source: D) -> Result<u32, D::Error> {
    let id = u32::deserialize(source)?;
    if id != crate::SCENARIO_ID {
        return Err(D::Error::custom(format!(
            "无人岛数据要求 scenario_id = 11，实际为 {id}"
        )));
    }
    Ok(id)
}

fn training_table<'de, D: Deserializer<'de>>(source: D) -> Result<Vec<Vec<[i32; 7]>>, D::Error> {
    let rows = <[Vec<[i32; 7]>; 5]>::deserialize(source)?;
    for (i, training) in rows.iter().enumerate() {
        if training.len() != 5 {
            return Err(D::Error::custom(format!("training_basic_value[{i}] 应有五档")));
        }
        for row in training {
            if row[i] <= 0 || row[..6].iter().any(|&v| !(0..=100).contains(&v)) || !(-100..=100).contains(&row[6]) {
                return Err(D::Error::custom(format!("training_basic_value[{i}] 数值越界")));
            }
        }
    }
    Ok(rows.into())
}

// 校验使用连续行号的专表。具有保留行号的表单独处理。
fn check_ids(table: &str, ids: impl IntoIterator<Item = u16>, count: usize) -> Result<()> {
    let mut ids: Vec<_> = ids.into_iter().collect();
    ensure!(ids.len() == count, "{table} 应有 {count} 行，实际 {} 行", ids.len());
    ids.sort_unstable();
    for (i, id) in ids.into_iter().enumerate() {
        ensure!(
            usize::from(id) == i + 1,
            "{table} 行号重复或缺失，预期 {}，实际 {id}",
            i + 1
        );
    }
    Ok(())
}

#[cfg(test)]
fn assets() -> Result<serde_json::Value> {
    let bytes = std::fs::read(crate::testing::data_dir().join(SCENARIO_DATA_FILE))?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing;

    #[test]
    fn loaded_tables_do_not_depend_on_export_order() -> Result<()> {
        let mut source = assets()?;
        for group in ["facilities", "plans", "checkpoints", "training"] {
            for rows in source[group].as_object_mut().expect("专表分组").values_mut() {
                rows.as_array_mut().expect("专表行").reverse();
            }
        }
        let data = IslandData::load(testing::data_dir())?;
        assert_eq!(data.scenario_id, 11);
        assert_eq!(data.initial_limits(), [2500, 2200, 2200, 2000, 1400]);
        assert_eq!(data, IslandData::parse(&source.to_string())?);
        Ok(())
    }

    // 独立于表间一致性校验，防止预算与两条线一同改错，或遗漏档位差异。
    #[test]
    fn published_budgets_and_checkpoint_values() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        for (deck, targets) in [
            (0, [300, 300, 400, 400, 600]),
            (1, [300, 400, 500, 500, 700]),
            (2, [300, 400, 500, 500, 700]),
            (3, [400, 500, 600, 600, 800]),
        ] {
            for (period, target) in (1..=5).zip(targets) {
                let window = data.plans().get(deck, period)?;
                assert_eq!(window.target(), target, "档位 {deck} 第 {period} 期预算");
                assert_eq!(window.half(), target / 200 * 100, "档位 {deck} 第 {period} 期前半线");
            }
        }
        let table = data.checkpoints();
        for (period, good, great, step, cap) in [
            (1, (5, 15, Some(3)), (10, 20, Some(5)), 10, 20),
            (2, (10, 25, Some(5)), (20, 40, Some(10)), 10, 20),
            (3, (20, 45, Some(5)), (30, 60, Some(10)), 10, 25),
            (4, (30, 60, Some(10)), (45, 80, Some(15)), 10, 25),
            (5, (45, 80, None), (60, 120, None), 8, 30),
        ] {
            for (state, expected) in [(1, good), (2, great)] {
                let b = table.get(period, state)?;
                let values = (b.training(), b.hint(), b.development());
                assert_eq!(values, expected, "第 {period} 期档位 {state}");
            }
            for excess in 0..=300 {
                let expected = (excess / step).min(cap);
                let actual = u32::from(table.recovery(period, excess)?);
                assert_eq!(actual, expected, "第 {period} 期溢出 {excess}");
            }
        }
        Ok(())
    }

    #[test]
    fn reject_other_scenarios_and_malformed_training_rows() -> Result<()> {
        let input = assets()?;
        for (key, value) in [
            ("scenario_id", json!(15)),
            ("training_basic_value", json!([[], [], [], [], []])),
            ("training_basic_value", json!(vec![[[0; 7]]; 6])),
            ("training_basic_value", json!(vec![[[0; 6]]; 5])),
        ] {
            let mut source = input.clone();
            source[key] = value;
            assert!(IslandData::parse(&source.to_string()).is_err(), "{key}");
            assert!(serde_json::from_value::<IslandData>(source).is_err(), "{key}");
        }
        Ok(())
    }

    #[test]
    fn legacy_passives_are_validated_but_do_not_supply_effects() -> Result<()> {
        let mut source = assets()?;
        let row = source["passive_effects"]["30019"].clone();
        source["passive_effects"]["39999"] = row;
        let data = IslandData::parse(&source.to_string())?;
        assert!(data.card_effects(39999, 0, None, false).is_err());
        for card in ["30019", "30044"] {
            source["passive_effects"].as_object_mut().expect("卡表").remove(card);
            let data = IslandData::parse(&source.to_string())?;
            assert!(data.card_effects(card.parse()?, 0, None, false)?.unlocked);
        }
        source["passive_effects"]["39999"]["training"] = json!(101);
        assert!(IslandData::parse(&source.to_string()).is_err());
        source["passive_effects"] = json!({});
        assert!(IslandData::parse(&source.to_string()).is_err());
        Ok(())
    }

    #[test]
    fn missing_group_and_misspelled_key_are_errors() -> Result<()> {
        let input = assets()?;
        for group in ["facilities", "plans", "checkpoints", "training"] {
            let mut source = input.clone();
            source[group]["typo"] = json!(0);
            assert!(IslandData::parse(&source.to_string()).is_err(), "{group}");
            source.as_object_mut().expect("剧本根").remove(group);
            assert!(IslandData::parse(&source.to_string()).is_err(), "{group}");
        }
        Ok(())
    }
}

//! 支援卡灵感池。卡内的 hint_group 是抽签单位，技能组和稀有度是局内累计单位。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;

// 两服主表共同的普通卡逐字段一致。另存日服独有卡，台服不能从这些卡领取。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tables {
    shared: BTreeMap<u32, HintPool>,
    jp_only: BTreeMap<u32, HintPool>,
}

// 剧本内置的只读规则，各局和搜索分支共用，宿主仍只需提供原有的数据根。
static TABLES: LazyLock<serde_json::Result<Tables>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../data/hints.json")));

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HintPool {
    // support_card_effect_table 的 type=17。按各突破档满级，在非负节点间线性插值后向下取整。
    bonus: [u8; 5],
    // 保留 single_mode_hint_gain 的原组号，部分卡中间有空号。
    groups: BTreeMap<u32, HintReward>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum HintReward {
    // 技能按 skill_data 映射。表中 levels 为基础等级，领取时再加卡面加成。
    Skill { group: u32, rarity: u8, levels: u8 },
    // 同组无条件行合并为速、耐、力、根、智、技能 Pt。30098 的条件 830098 暂不启用。
    Stats([i32; 6]),
}

impl HintPool {
    /// 取当前服别可用的卡池。该服无卡片记录时返回空。
    pub(crate) fn get(card: u32, taiwan: bool) -> Result<Option<&'static Self>> {
        let tables = TABLES.as_ref().map_err(|err| anyhow!("解析支援卡灵感池失败：{err}"))?;
        Ok(match tables.shared.get(&card) {
            None if !taiwan => tables.jp_only.get(&card),
            common => common,
        })
    }

    /// 按卡内组号列出属性组与仍可提升等级的技能组，每组只出现一次。
    pub(crate) fn candidates(&self, can_raise: impl Fn(u32, u8) -> bool) -> impl Iterator<Item = u32> {
        self.groups.iter().filter_map(move |(&id, reward)| match *reward {
            HintReward::Skill { group, rarity, .. } if !can_raise(group, rarity) => None,
            _ => Some(id),
        })
    }

    /// 以卡内组号与突破档查出本次增量，技能已计入该档的灵感等级加成。
    pub(crate) fn reward(&self, group: u32, rank: u32) -> Result<HintReward> {
        let bonus = self.bonus.get(rank as usize).context("灵感卡片突破档越界")?;
        let mut reward = *self
            .groups
            .get(&group)
            .with_context(|| format!("卡片缺少灵感组 {group}"))?;
        if let HintReward::Skill { levels, .. } = &mut reward {
            *levels = levels.checked_add(*bonus).context("灵感等级加成溢出")?;
        }
        Ok(reward)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regional_pools_keep_original_group_numbers_and_one_stat_group_per_card() -> Result<()> {
        let tables = TABLES.as_ref().expect("灵感池可解析");
        for (pools, cards, skills) in [(&tables.shared, 466, 3286), (&tables.jp_only, 69, 729)] {
            assert_eq!(pools.len(), cards);
            let mut count = 0;
            for (&card, pool) in pools {
                assert!(!tables.shared.contains_key(&card) || !tables.jp_only.contains_key(&card));
                assert_eq!(pool.candidates(|_, _| false).count(), 1, "卡 {card} 属性组");
                for (&group, reward) in &pool.groups {
                    assert!(group > 0);
                    match reward {
                        HintReward::Skill { group, rarity, levels } => {
                            assert!(*group > 0 && *rarity > 0 && (1..=5).contains(levels));
                            assert!(pool.bonus.iter().all(|bonus| *bonus <= 5 - *levels));
                            count += 1;
                        }
                        HintReward::Stats(values) => assert!(values.iter().any(|&v| v > 0)),
                    }
                }
            }
            assert_eq!(count, skills);
        }
        let speed = HintPool::get(10050, true)?.context("缺少 10050")?;
        assert!(speed.reward(8, 0).is_err());
        assert_eq!(speed.reward(9, 0)?, HintReward::Stats([6, 0, 2, 0, 0, 0]));
        let power = HintPool::get(30098, false)?.context("缺少 30098")?;
        assert_eq!(power.reward(1, 4)?, HintReward::Stats([0, 2, 6, 0, 0, 0]));
        Ok(())
    }

    #[test]
    fn type_17_bonus_is_added_once_at_each_rank_cap() -> Result<()> {
        for (card, expected) in [
            (10001, [2, 2, 2, 3, 3]),
            (20001, [3, 3, 3, 3, 3]),
            (30044, [1, 1, 1, 3, 4]),
            (30227, [3, 3, 4, 4, 5]),
            (30260, [2, 2, 2, 2, 2]),
        ] {
            let pool = HintPool::get(card, true)?.context("共同卡池缺失")?;
            for (rank, value) in expected.into_iter().enumerate() {
                let HintReward::Skill { levels, .. } = pool.reward(1, rank as u32)? else {
                    anyhow::bail!("卡 {card} 第一组应为技能");
                };
                assert_eq!(levels, value, "卡 {card} 突破档 {rank}");
            }
            assert!(pool.reward(1, 5).is_err());
        }
        Ok(())
    }
}

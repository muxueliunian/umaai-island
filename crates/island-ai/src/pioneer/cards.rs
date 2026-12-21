//! 支援卡实际等级、训练前牵绊和已学技能。只依赖当前及已发生的行动。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, ensure};
use island_core::game::restore::DeckInput;
use island_core::{Action, IslandData};
use serde::Deserialize;

#[derive(Deserialize)]
struct Levels {
    limits: [usize; 5],
    exp: Vec<u32>,
}

#[derive(Deserialize)]
struct TaiwanTables {
    levels: BTreeMap<u32, Levels>,
    groups: BTreeMap<u32, u32>,
    skills: BTreeMap<u32, u8>,
    top_rank_score: i32,
}

fn tables() -> Result<&'static TaiwanTables> {
    static TABLES: LazyLock<serde_json::Result<TaiwanTables>> =
        LazyLock::new(|| serde_json::from_str(include_str!("../../../../data/tw_pioneer.json")));
    TABLES.as_ref().map_err(|e| anyhow!("无法加载台服经验与技能表：{e}"))
}

pub(super) fn top_rank_score() -> Result<i32> {
    Ok(tables()?.top_rank_score)
}

#[derive(Deserialize)]
pub(super) struct Support {
    position: u8,
    support_card_id: u32,
    limit_break_count: u8,
    exp: u32,
}

impl Support {
    fn level(&self) -> Result<u8> {
        let curve = tables()?
            .levels
            .get(&(self.support_card_id / 10000))
            .context("支援卡稀有度越界")?;
        let cap = *curve
            .limits
            .get(usize::from(self.limit_break_count))
            .context("支援卡突破档越界")?;
        let exp = curve.exp.get(..cap).context("支援卡经验阈值缺失")?;
        let level = exp.partition_point(|&threshold| threshold <= self.exp);
        ensure!(level > 0, "支援卡经验未达等级下限");
        Ok(level.try_into()?)
    }
}

pub(super) fn deck(uma_id: u32, supports: &[Support; 6]) -> Result<DeckInput> {
    let mut cards = [0; 6];
    let mut card_levels = [0; 6];
    for card in supports {
        ensure!((1..=6).contains(&card.position), "支援卡位置越界");
        let slot = usize::from(card.position - 1);
        ensure!(cards[slot] == 0, "支援卡位置重复");
        card_levels[slot] = card.level()?;
        cards[slot] = card.support_card_id * 10 + u32::from(card.limit_break_count);
    }
    Ok(DeckInput {
        uma_id,
        cards,
        card_levels,
        inherit_blue: None,
        extra_count: None,
    })
}

#[derive(Deserialize)]
pub(super) struct Skill {
    pub(super) skill_id: u32,
}

pub(super) fn learned(skills: &[Skill]) -> Result<[u16; 3]> {
    let mut result = [0_u16; 3];
    let mut seen = BTreeSet::new();
    for skill in skills {
        let id = skill.skill_id;
        ensure!(seen.insert(id), "已学技能 {id} 重复");
        let mask = tables()?
            .skills
            .get(&id)
            .with_context(|| format!("台服主表缺少技能 {id}"))?;
        for (slot, count) in result.iter_mut().enumerate() {
            if mask & (1 << slot) != 0 {
                *count = count.checked_add(1).context("已学技能数越界")?;
            }
        }
    }
    Ok(result)
}

// 只认本局团体卡对应的情热状态。单个布尔量不能表达多张团体卡的独立状态。
pub(super) fn group_effect(cards: &[u32; 6], effects: &[u32]) -> Result<Option<bool>> {
    let groups = &tables()?.groups;
    let mut equipped = cards.iter().filter_map(|code| groups.get(&(code / 10)));
    let effect = equipped.next();
    ensure!(equipped.next().is_none(), "不支持多张团体卡的独立情热状态");
    for id in groups.values().filter(|id| effects.contains(id)) {
        ensure!(Some(id) == effect, "情热状态与团体卡不符");
    }
    Ok(effect.map(|id| effects.contains(id)))
}

#[derive(Deserialize)]
pub(super) struct Success {
    turn: u8,
    command_id: u16,
    training_partner_array: Vec<u32>,
    evaluation: [u8; 6],
}

pub(super) fn friend_counts(
    deck: &DeckInput,
    data: &IslandData,
    trains: &[Success],
    clicks: [u32; 5],
    through: u8,
) -> Result<[u8; 6]> {
    let specialties = deck.friendship_specialties(data)?;
    let mut counts = [0; 6];
    let mut ordinary = [0; 5];
    let mut last = 0;
    for record in trains {
        ensure!(
            last < record.turn && record.turn <= through,
            "成功训练记录超前或顺序异常"
        );
        last = record.turn;
        let mut training = None;
        for slot in 0..5 {
            if Action::Train(slot).command_id(last)? == Some(record.command_id) {
                training = Some(slot);
                break;
            }
        }
        let training = training.context("成功训练指令与回合不符")?;
        if Action::Train(training).command_id(1)? == Some(record.command_id) {
            ordinary[usize::from(training)] += 1;
        }
        for (slot, specialty) in specialties.iter().enumerate() {
            if *specialty == Some(training)
                && record.evaluation[slot] >= 80
                && record.training_partner_array.contains(&(slot as u32 + 1))
            {
                counts[slot] = (counts[slot] + 1).min(5);
            }
        }
    }
    ensure!(ordinary == clicks, "普通训练成功次数与历史不符");
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_uses_experience_and_limit_break_cap() -> Result<()> {
        let mut support = Support {
            position: 1,
            support_card_id: 30081,
            limit_break_count: 0,
            exp: 23884,
        };
        assert_eq!(support.level()?, 29);
        support.exp = 23885;
        assert_eq!(support.level()?, 30);
        support.exp = 118185;
        assert_eq!(support.level()?, 30);
        support.limit_break_count = 4;
        assert_eq!(support.level()?, 50);
        Ok(())
    }

    #[test]
    fn passion_requires_the_corresponding_group_card() -> Result<()> {
        let mut cards = [300814, 300624, 302634, 300194, 300440, 302574];
        assert_eq!(group_effect(&cards, &[26])?, Some(false));
        assert_eq!(group_effect(&cards, &[26, 100])?, Some(true));
        assert!(group_effect(&cards, &[101]).is_err());
        cards[1] = 300674;
        assert!(group_effect(&cards, &[100]).is_err());
        Ok(())
    }
}

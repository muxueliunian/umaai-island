//! 领取灵感。标记、选卡、事件时点和牵绊由各事件来源处理。

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use rand::Rng;
use rand::seq::IndexedRandom;

use super::IslandGame;
use crate::data::{HintPool, HintReward};

const INLINE_GROUPS: usize = 32;

// 按领取前的等级固定候选和顺序，之后只移除本次已抽到的技能组。
#[derive(Default)]
struct HintChoices {
    inline: [u32; INLINE_GROUPS],
    extended: Option<Vec<u32>>,
    len: usize,
}

impl HintChoices {
    fn new(groups: impl Iterator<Item = u32>) -> Result<Self> {
        let mut choices = Self::default();
        if matches!(groups.size_hint().1, Some(0..=INLINE_GROUPS)) {
            for group in groups {
                *choices.inline.get_mut(choices.len).context("灵感组数超过迭代器上限")? = group;
                choices.len += 1;
            }
        } else {
            let extended: Vec<_> = groups.collect();
            choices.len = extended.len();
            choices.extended = Some(extended);
        }
        Ok(choices)
    }

    fn remaining(&mut self) -> &mut [u32] {
        let groups = self.extended.as_deref_mut().unwrap_or(&mut self.inline);
        &mut groups[..self.len]
    }

    fn choose(&mut self, rng: &mut impl Rng) -> Option<u32> {
        self.remaining().choose(rng).copied()
    }

    fn remove(&mut self, group: u32) -> Result<()> {
        let groups = self.remaining();
        let index = groups
            .iter()
            .position(|&id| id == group)
            .context("缺少已抽取的灵感组")?;
        // 卡内组号唯一，移除后保留其余组与随机下标的对应顺序。
        groups.copy_within(index + 1.., index);
        self.len -= 1;
        Ok(())
    }
}

/// 本局已获得的技能灵感等级，按技能组和稀有度分开累计。同一技能的各来源共享上限。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintLedger(BTreeMap<(u32, u8), u8>);

impl HintLedger {
    const MAX_LEVEL: u8 = 5;

    /// 查询指定技能组和稀有度的灵感等级，未获得时返回 0。
    pub fn level(&self, group: u32, rarity: u8) -> u8 {
        self.0.get(&(group, rarity)).copied().unwrap_or(0)
    }

    /// 按技能组、稀有度升序返回已获得的 (技能组、稀有度、等级)。
    pub fn iter(&self) -> impl Iterator<Item = (u32, u8, u8)> {
        self.0.iter().map(|(&(group, rarity), &level)| (group, rarity, level))
    }
}

impl IslandGame {
    fn card_hints(&self, slot: usize) -> Result<Option<(&'static HintPool, u32)>> {
        let card = self.base.deck.get(slot).context("灵感卡槽越界")?;
        if !(0..=4).contains(&card.card_type) {
            return Ok(None);
        }
        Ok(HintPool::get(card.card_id, self.taiwan_training)?.map(|pool| (pool, card.rank)))
    }

    /// 使用训练后的牵绊计算灵感次数，奖励每次单独抽取，牵绊只增加一次。
    pub(super) fn award_training_hint(&mut self, slot: usize, rng: &mut impl Rng) -> Result<()> {
        let card = self.base.deck.get(slot).context("训练灵感卡槽越界")?;
        ensure!((0..=4).contains(&card.card_type), "训练灵感需要普通支援卡");
        self.award_hint(slot, rng)?;
        self.base.add_friendship(&mut self.persons, slot, 5);
        Ok(())
    }

    /// 建设和评价先从当前服别有可领组的普通卡中等概率选一张。无候选卡时不发奖励。
    pub(super) fn award_support_hint(&mut self, rng: &mut impl Rng) -> Result<()> {
        let mut candidates = Vec::with_capacity(self.base.deck.len());
        for slot in 0..self.base.deck.len() {
            if let Some((pool, _)) = self.card_hints(slot)?
                && self.available_groups(pool).next().is_some()
            {
                candidates.push(slot);
            }
        }
        if let Some(&slot) = candidates.choose(rng) {
            self.award_hint(slot, rng)?;
        }
        Ok(())
    }

    fn available_groups<'a>(&'a self, pool: &'a HintPool) -> impl Iterator<Item = u32> + 'a {
        pool.candidates(move |group, rarity| self.hints.can_raise(group, rarity))
    }

    /// 从指定卡抽取一次灵感事件。额外次数依当前牵绊计算，技能组在同次内不重复。
    pub(super) fn award_hint(&mut self, slot: usize, rng: &mut impl Rng) -> Result<()> {
        let Some((pool, rank)) = self.card_hints(slot)? else {
            return Ok(());
        };
        let deck = &self.base.deck;
        let extra = if self.card_unlocked(slot) {
            deck[slot].calc_threshold_effect(deck).hint_count_bonus
        } else {
            0
        };
        ensure!(extra >= 0, "额外灵感次数不能为负");
        // 日服 30298 在同一次建设中出现两条不同技能。组间等概率和属性可重复为离线假设。
        let mut candidates = HintChoices::new(self.available_groups(pool))?;
        for _ in 0..=extra {
            let Some(group) = candidates.choose(rng) else {
                break;
            };
            self.award_hint_group(slot, group)?;
            if extra > 0 && matches!(pool.reward(group, rank)?, HintReward::Skill { .. }) {
                candidates.remove(group)?;
            }
        }
        Ok(())
    }

    /// 按零基卡槽和卡内 hint_group 领取一整组。卡槽或组号不存在时返回错误。
    pub(super) fn award_hint_group(&mut self, slot: usize, group: u32) -> Result<()> {
        let (pool, rank) = self.card_hints(slot)?.context("当前服别的该卡没有灵感池")?;
        match pool.reward(group, rank)? {
            HintReward::Skill { group, rarity, levels } => self.add_skill_hint(group, rarity, levels),
            HintReward::Stats(gain) => self.award_stats(gain),
        }
    }

    /// 叠加灵感至 Lv5，仅将净增等级计入引擎评分。技能组与稀有度必须为正数。
    pub(in crate::game) fn add_skill_hint(&mut self, group: u32, rarity: u8, levels: u8) -> Result<()> {
        self.hints.add(&mut self.base.uma.total_hints, group, rarity, levels)
    }
}

impl HintLedger {
    fn can_raise(&self, group: u32, rarity: u8) -> bool {
        self.level(group, rarity) < Self::MAX_LEVEL
    }

    fn capped_gain(before: u8, levels: u8) -> u8 {
        levels.min(Self::MAX_LEVEL.saturating_sub(before))
    }

    /// 预览本笔灵感的净增量，与实际领取共用等级上限，不改动账本。
    pub(super) fn gain(&self, group: u32, rarity: u8, levels: u8) -> u8 {
        Self::capped_gain(self.level(group, rarity), levels)
    }

    pub(super) fn add(&mut self, total: &mut i32, group: u32, rarity: u8, levels: u8) -> Result<()> {
        ensure!(group > 0 && rarity > 0, "技能组或稀有度无效");
        let before = self.level(group, rarity);
        let after = before + Self::capped_gain(before, levels);
        if after > before {
            // 引擎总数包含初始技能折扣，不能用本局账本求和覆盖。
            *total = total
                .checked_add(i32::from(after - before))
                .context("累计灵感等级溢出")?;
            self.0.insert((group, rarity), after);
        }
        Ok(())
    }
}

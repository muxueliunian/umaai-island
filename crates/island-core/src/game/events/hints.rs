//! 领取灵感。标记、选卡、事件时点和牵绊由各事件来源处理。

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use rand::Rng;
use rand::seq::IndexedRandom;

use super::IslandGame;
use crate::data::{HintPool, HintReward};

const MAX_LEVEL: u8 = 5;

// 实录只选择本次的卡和组。实际属性、技能等级及牵绊仍由卡池与局面计算。
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::game) struct HintDraw {
    pub(in crate::game) slot: usize,
    group: u32,
}

// 每个阶段至多一笔建设或评价灵感。训练可有多个领取者，缺项时不能回退到模型。
pub(in crate::game) enum HintInput<'a> {
    Sample,
    Recorded {
        support: Option<HintDraw>,
        training: &'a [HintDraw],
    },
}

impl HintInput<'_> {
    // None 表示本次允许按模型抽取。实录必须与当前奖励来源一一对应。
    fn take(&mut self, recipient: Option<usize>) -> Result<Option<HintDraw>> {
        let Self::Recorded { support, training } = self else {
            return Ok(None);
        };
        let draw = match recipient {
            None => support.take().context("缺少建设或评价灵感记录")?,
            Some(slot) => {
                let (draw, tail) = training.split_first().context("缺少训练灵感记录")?;
                ensure!(draw.slot == slot, "训练灵感与领取卡槽不符");
                *training = tail;
                *draw
            }
        };
        Ok(Some(draw))
    }

    pub(in crate::game) fn finish(self) -> Result<()> {
        if let Self::Recorded { support, training } = self {
            ensure!(support.is_none() && training.is_empty(), "本阶段有未消费的灵感记录");
        }
        Ok(())
    }
}

/// 本局已获得的技能灵感等级，按技能组和稀有度分开累计。同一技能的各来源共享上限。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HintLedger(BTreeMap<(u32, u8), u8>);

impl HintLedger {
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

    fn redeem_observed(&mut self, draw: HintDraw) -> Result<()> {
        let (pool, _) = self.card_hints(draw.slot)?.context("实录灵感来源卡没有可用卡池")?;
        let deck = &self.base.deck;
        ensure!(
            deck[draw.slot].calc_threshold_effect(deck).hint_count_bonus == 0,
            "连续回放尚不支持一张卡的多次灵感奖励"
        );
        ensure!(
            self.available_groups(pool).any(|id| id == draw.group),
            "卡槽 {} 的灵感组 {} 不存在或已满级",
            draw.slot,
            draw.group
        );
        self.award_hint_group(draw.slot, draw.group)
    }

    /// 使用训练后的牵绊计算灵感次数，奖励每次单独抽取，牵绊只增加一次。
    pub(super) fn award_training_hint(
        &mut self,
        slot: usize,
        rng: &mut impl Rng,
        hints: &mut HintInput<'_>,
    ) -> Result<()> {
        let card = self.base.deck.get(slot).context("训练灵感卡槽越界")?;
        ensure!((0..=4).contains(&card.card_type), "训练灵感需要普通支援卡");
        if let Some(draw) = hints.take(Some(slot))? {
            self.redeem_observed(draw)?;
        } else {
            self.award_hint(slot, rng)?;
        }
        self.base.add_friendship(&mut self.persons, slot, 5);
        Ok(())
    }

    /// 建设和评价先从当前服别有可领组的普通卡中等概率选一张。无候选卡时不发奖励。
    pub(in crate::game) fn award_support_hint(&mut self, rng: &mut impl Rng, hints: &mut HintInput<'_>) -> Result<()> {
        if let Some(draw) = hints.take(None)? {
            return self.redeem_observed(draw);
        }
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
        pool.candidates(move |group, rarity| self.hints.level(group, rarity) < MAX_LEVEL)
    }

    /// 从指定卡抽取一次灵感事件。额外次数依当前牵绊计算，技能组在同次内不重复。
    pub(super) fn award_hint(&mut self, slot: usize, rng: &mut impl Rng) -> Result<()> {
        let Some((pool, rank)) = self.card_hints(slot)? else {
            return Ok(());
        };
        let deck = &self.base.deck;
        let extra = deck[slot].calc_threshold_effect(deck).hint_count_bonus;
        ensure!(extra >= 0, "额外灵感次数不能为负");
        // 日服 30298 在同一次建设中出现两条不同技能。组间等概率和属性可重复为离线假设。
        let mut candidates: Vec<_> = self.available_groups(pool).collect();
        for _ in 0..=extra {
            let Some(&group) = candidates.choose(rng) else {
                break;
            };
            self.award_hint_group(slot, group)?;
            if extra > 0 && matches!(pool.reward(group, rank)?, HintReward::Skill { .. }) {
                candidates.retain(|&id| id != group);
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
    pub(super) fn add(&mut self, total: &mut i32, group: u32, rarity: u8, levels: u8) -> Result<()> {
        ensure!(group > 0 && rarity > 0, "技能组或稀有度无效");
        let before = self.level(group, rarity);
        let after = before.saturating_add(levels).min(MAX_LEVEL);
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

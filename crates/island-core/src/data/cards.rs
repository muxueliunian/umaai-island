//! 支援卡的普通词条、常驻固有与解锁等级。动态固有在训练时结合当次局面求值。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use umasim::game::CardTrainingEffect;

/// 一张卡在本服、本等级的固定效果。岛训练分别折算常规与固有词条。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CardEffects {
    /// 实际等级。
    pub(crate) level: u8,
    /// 是否满足本服固有的等级条件，无固有时为真。
    pub(crate) unlocked: bool,
    /// 未合入固有的常规词条。台服塔克额外含实际等级的事件效果和回复量百分数。
    pub(crate) regular: CardTrainingEffect,
    /// 已解锁的常驻固有，未解锁时各项均为零。
    pub(crate) permanent: CardTrainingEffect,
    /// 常规与已解锁常驻固有的粉丝加成百分数之和。
    pub(crate) fan_bonus: u32,
}

// 紧凑数组的字段顺序见 scripts/export_card_effects.py。零级表示该卡没有固有。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rows {
    cards: Vec<Card>,
    unlocks: Vec<(u32, u8)>,
}

type EffectLine = (u8, [i8; 11]);

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Card {
    id: u32,
    rarity: u8,
    regular: Vec<EffectLine>,
    permanent: Vec<(u8, u8)>,
}

impl Card {
    fn validate(&self, unlock: u8) -> Result<()> {
        ensure!((1..=3).contains(&self.rarity), "稀有度越界");
        ensure!(self.id / 10000 == u32::from(self.rarity), "卡号与稀有度不符");
        ensure!(unlock <= self.max_level(4), "固有等级超出满突破上限");
        ensure!(unlock > 0 || self.permanent.is_empty(), "常驻固有缺少解锁等级");
        ensure!(!self.regular.is_empty(), "普通词条为空");
        let mut previous = 0;
        for &(kind, values) in &self.regular {
            check_kind(kind, previous)?;
            previous = kind;
            ensure!(
                values.iter().all(|v| (-1..=100).contains(v)) && values.iter().any(|&v| v > 0),
                "普通词条 {kind} 的锚点无效"
            );
        }
        previous = 0;
        for &(kind, value) in &self.permanent {
            check_kind(kind, previous)?;
            previous = kind;
            ensure!((1..=100).contains(&value), "常驻词条 {kind} 数值无效");
        }
        Ok(())
    }

    // 导出时逐档核对 support_card_limit。
    fn max_level(&self, rank: u8) -> u8 {
        15 + 5 * (self.rarity + rank)
    }

    fn effects(&self, level: u8, unlock: u8) -> CardEffects {
        let mut result = CardEffects {
            level,
            unlocked: level >= unlock,
            ..Default::default()
        };
        for &(kind, values) in &self.regular {
            let value = interpolate(&values, level);
            apply(&mut result.regular, &mut result.fan_bonus, kind, value);
        }
        if result.unlocked {
            for &(kind, value) in &self.permanent {
                apply(&mut result.permanent, &mut result.fan_bonus, kind, i32::from(value));
            }
        }
        result
    }
}

fn check_kind(kind: u8, previous: u8) -> Result<()> {
    ensure!(kind > previous, "词条 {kind} 重复或未按类型升序排列");
    ensure!(matches!(kind, 1..=8 | 15 | 16 | 25..=28 | 30 | 31), "未知词条 {kind}");
    Ok(())
}

fn apply(target: &mut CardTrainingEffect, fans: &mut u32, kind: u8, value: i32) {
    match kind {
        16 => *fans += value as u32,
        25 => target.event_recovery_amount_up += value,
        26 => target.event_effect_up += value,
        _ => {
            target.add_effect_line(i32::from(kind), value);
        }
    }
}

// init 取 Lv1，-1 表示缺锚。首锚前尚未解锁，末锚后保持末值。
fn interpolate(values: &[i8; 11], level: u8) -> i32 {
    let mut left = 0;
    let mut start = 0;
    for (right, &value) in [1, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50].into_iter().zip(values) {
        if value == -1 {
            continue;
        }
        let end = i32::from(value);
        if right > level {
            if left == 0 {
                return 0;
            }
            return (start * i32::from(right - level) + end * i32::from(level - left)) / i32::from(right - left);
        }
        left = right;
        start = end;
    }
    start
}

type Catalog = BTreeMap<u32, (Card, u8)>;

fn build(shared: &Rows, region: Rows) -> Result<Catalog> {
    let mut unlocks = BTreeMap::new();
    for (id, level) in shared.unlocks.iter().copied().chain(region.unlocks) {
        ensure!(unlocks.insert(id, level).is_none(), "卡 {id} 固有等级重复");
    }
    let mut cards = BTreeMap::new();
    for card in shared.cards.iter().cloned().chain(region.cards) {
        let id = card.id;
        let unlock = unlocks
            .remove(&id)
            .with_context(|| format!("卡 {id} 重复或缺少固有等级记录"))?;
        card.validate(unlock).with_context(|| format!("卡 {id} 无效"))?;
        cards.insert(id, (card, unlock));
    }
    ensure!(unlocks.is_empty() && !cards.is_empty(), "固有等级与卡片集合不符");
    Ok(cards)
}

// 台服塔克的两条事件曲线与常规词条共用等级插值。只在构建台服目录时合入。
fn taiwan_catalog(shared: &Rows, region: Rows) -> Result<Catalog> {
    let mut cards = build(shared, region)?;
    let friends: BTreeMap<u32, [EffectLine; 2]> =
        serde_json::from_str(include_str!("../../../../data/tw_friend.json"))?;
    ensure!(friends.keys().copied().eq([10128, 30257]), "台服塔克事件曲线缺失或多出");
    for (id, lines) in friends {
        ensure!(matches!(lines, [(25, _), (26, _)]), "卡 {id} 事件词条类型无效");
        let (card, unlock) = cards.get_mut(&id).context("台服卡表缺少塔克")?;
        card.regular.extend(lines);
        card.regular.sort_unstable_by_key(|line| line.0);
        card.validate(*unlock).with_context(|| format!("塔克卡片 {id} 无效"))?;
    }
    Ok(cards)
}

fn catalog(taiwan: bool) -> Result<&'static Catalog> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Asset {
        shared: Rows,
        jp: Rows,
        tw: Rows,
    }
    static TABLES: LazyLock<Result<(Catalog, Catalog)>> = LazyLock::new(|| {
        let asset: Asset = serde_json::from_str(include_str!("../../../../data/card_effects.json"))?;
        Ok((
            build(&asset.shared, asset.jp)?,
            taiwan_catalog(&asset.shared, asset.tw)?,
        ))
    });
    let (jp, tw) = TABLES.as_ref().map_err(|err| anyhow!("支援卡词条资产无效：{err:#}"))?;
    Ok(if taiwan { tw } else { jp })
}

/// 读取当前服别的等级曲线，缺卡或超出当前突破档上限时报错。
pub(super) fn resolve(id: u32, rank: u32, level: Option<u8>, taiwan: bool) -> Result<CardEffects> {
    let (card, unlock) = catalog(taiwan)?
        .get(&id)
        .with_context(|| format!("当前服务器缺少支援卡 {id}"))?;
    ensure!(rank <= 4, "卡 {id} 突破档 {rank} 越界");
    let max = card.max_level(rank as u8);
    let level = level.unwrap_or(max);
    ensure!((1..=max).contains(&level), "卡 {id} 等级 {level} 应在 1..={max}");
    Ok(card.effects(level, *unlock))
}

#[cfg(test)]
mod tests;

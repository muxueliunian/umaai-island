//! 单卡训练词条。岛训练先按卡所在设施换算各条效果，再合并到对应收益分量。

mod unique;

use anyhow::{Context, Result, ensure};
use umasim::game::{CardTrainingEffect, SupportCard};

use super::{TrainingConditions, numeric};
use crate::IslandData;
use crate::data::Passive;

// 行为速、耐、力、根、智、海之家，列为五维和技能 Pt。基础加成不折算。
const ISLAND_SCALE: [[i32; 6]; 6] = [
    [60, 0, 40, 0, 0, 50],
    [0, 50, 0, 30, 0, 70],
    [0, 30, 60, 0, 0, 70],
    [30, 0, 30, 50, 0, 70],
    [45, 0, 0, 0, 100, 70],
    [20, 15, 20, 15, 15, 70],
];

#[derive(Default)]
struct Factors {
    flat: i32,
    training: i32,
    motivation: i32,
    friendship: Vec<i32>,
}

#[derive(Default)]
pub(super) struct SupportEffects {
    factors: [Factors; 6],
    failure_drops: Vec<i32>,
    cost_drops: Vec<i32>,
    wisdom_recovery: i32,
}

impl SupportEffects {
    pub(super) fn resolve(
        deck: &[SupportCard],
        data: &IslandData,
        taiwan: bool,
        conditions: &TrainingConditions<'_>,
        island: bool,
    ) -> Result<Self> {
        let mut result = Self::default();
        let group = conditions.participants;
        for (slot, location) in group.supports() {
            let card = deck.get(slot).context("参训卡槽越界")?;
            let position = Position { slot, location, island };
            let effects = resolve_card(deck, card, data.passive(card.card_id), taiwan, conditions, position)?;
            let scale = if island {
                ISLAND_SCALE.get(location.unwrap_or(5)).context("岛训练设施越界")?
            } else {
                &[100; 6]
            };
            let shining = group.is_shining(slot);
            for (i, factor) in result.factors.iter_mut().enumerate() {
                factor.flat += effects.bonus[i];
                let at = |value: i32| value * scale[i] / 100;
                for part in effects.parts {
                    factor.training += at(part.training);
                    factor.motivation += at(part.motivation);
                    if shining && part.friendship > 0 {
                        factor.friendship.push(at(part.friendship));
                    }
                }
            }
            if shining {
                result.wisdom_recovery += effects.recovery;
            }
            if effects.failure_drop != 0 {
                result.failure_drops.push(effects.failure_drop);
            }
            if effects.cost_drop != 0 {
                result.cost_drops.push(effects.cost_drop);
            }
        }
        Ok(result)
    }

    pub(super) fn lower(
        &self,
        base: &[i32; 7],
        extras: &[i32; 6],
        growth: &[i32; 5],
        motivation: i32,
        heads: i32,
        house: i32,
    ) -> Result<[i32; 6]> {
        ensure!((1..=5).contains(&motivation), "干劲越界");
        let mut result = [0; 6];
        for (i, bonuses) in self.factors.iter().enumerate() {
            if base[i] == 0 {
                continue;
            }
            let rate = growth.get(i).copied().unwrap_or(0);
            // 绝不调时同训干劲加成可超过 400%。实机下限未确认，离线按零倍率封底。
            let mood = (1000 + (motivation - 3) * (100 + bonuses.motivation)).max(0);
            let amount = base[i] + extras[i] + bonuses.flat;
            result[i] =
                numeric::lower(amount, rate, &bonuses.friendship, bonuses.training, heads, house, mood)?.min(100);
        }
        Ok(result)
    }

    pub(super) fn failure(&self, vital: i32, threshold: i32, bias: i32) -> Result<u8> {
        numeric::failure(vital, threshold, &self.failure_drops, bias)
    }

    pub(super) fn vitality(&self, base: i32) -> Result<i32> {
        if base >= 0 {
            return Ok(if base == 0 { 0 } else { base + self.wisdom_recovery });
        }
        let mut amount = i128::from(base);
        let mut divisor = 1i128;
        for &drop in &self.cost_drops {
            ensure!((0..=10_000).contains(&drop), "体力消耗降低比例越界");
            amount = amount.checked_mul(i128::from(10_000 - drop)).context("体力系数溢出")?;
            divisor = divisor.checked_mul(10_000).context("体力分母溢出")?;
        }
        Ok((amount / divisor).try_into()?)
    }
}

#[derive(Clone, Copy, Default)]
struct Part {
    friendship: i32,
    motivation: i32,
    training: i32,
}

struct CardEffects {
    parts: [Part; 2],
    bonus: [i32; 6],
    recovery: i32,
    failure_drop: i32,
    cost_drop: i32,
}

// 卡槽标识局中这张卡，训练格取去重后的位置。海之家没有对应的五训格。
struct Position {
    slot: usize,
    location: Option<usize>,
    island: bool,
}

fn resolve_card(
    deck: &[SupportCard],
    card: &SupportCard,
    permanent: Passive,
    taiwan: bool,
    conditions: &TrainingConditions<'_>,
    position: Position,
) -> Result<CardEffects> {
    let panel = card.card_value();
    let locked = taiwan && card.rank * 5 + 15 + card.data.rarity * 5 < u32::from(permanent.tw_unlock);
    let mut effect = if locked {
        CardTrainingEffect::from(panel)
    } else {
        unique::resolve(card, deck, conditions, position)?
    };

    // 还原通用卡表中已合并的常驻词条。友情为乘算，其余两项为加算。
    let fixed_friend = i32::from(permanent.friendship);
    let regular = Part {
        friendship: (((100.0 + panel.youqing) * 100.0 / (100 + fixed_friend) as f32) - 100.0).round() as i32,
        motivation: panel.ganjing - i32::from(permanent.motivation),
        training: panel.xunlian - i32::from(permanent.training),
    };
    let unique = if locked {
        for (bonus, value) in effect.bonus.iter_mut().zip(permanent.locked_bonus) {
            *bonus -= i32::from(value);
        }
        Part::default()
    } else {
        Part {
            friendship: (((100.0 + effect.youqing) * 100.0 / (100 + regular.friendship) as f32) - 100.0).round() as i32,
            motivation: effect.ganjing - regular.motivation,
            training: effect.xunlian - regular.training,
        }
    };
    Ok(CardEffects {
        parts: [regular, unique],
        bonus: effect.bonus,
        recovery: effect.wiz_vital_bonus,
        failure_drop: (effect.fail_rate_drop * 100.0).round() as i32,
        cost_drop: (effect.vital_cost_drop * 100.0).round() as i32,
    })
}

#[cfg(test)]
mod tests;

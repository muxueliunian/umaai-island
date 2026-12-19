//! 单卡训练词条。岛训练先按卡所在设施换算各条效果，再合并到对应收益分量。

mod unique;

use anyhow::{Context, Result, ensure};
use umasim::game::{CardTrainingEffect, SupportCard};

use super::{TrainingConditions, numeric};
use crate::data::CardEffects;
use crate::game::bounded::Bounded;

// 行为速、耐、力、根、智、海之家，列为五维和技能 Pt。基础加成不折算。
const ISLAND_SCALE: [[i32; 6]; 6] = [
    [60, 0, 40, 0, 0, 50],
    [0, 50, 0, 30, 0, 70],
    [0, 30, 60, 0, 0, 70],
    [30, 0, 30, 50, 0, 70],
    [45, 0, 0, 0, 100, 70],
    [20, 15, 20, 15, 15, 70],
];

fn push_effect<const N: usize>(list: &mut Bounded<i32, N>, value: i32) -> Result<()> {
    list.try_push(value).context("支援效果项数超限")
}

// 六张卡各有常规、固有两项友情，失败率和体力消耗下降则每卡各合并为一项。
#[derive(Default)]
struct Factors {
    training: i32,
    motivation: i32,
    friendship: Bounded<i32, 12>,
}

#[derive(Default)]
pub(super) struct SupportEffects {
    flat: [i32; 6],
    factors: [Factors; 6],
    shared_rates: bool,
    failure_drops: Bounded<i32, 6>,
    cost_drops: Bounded<i32, 6>,
    wisdom_recovery: i32,
}

impl SupportEffects {
    pub(super) fn resolve(
        deck: &[SupportCard],
        cards: &[CardEffects],
        conditions: &TrainingConditions<'_>,
        island: bool,
    ) -> Result<Self> {
        let mut result = Self {
            shared_rates: !island,
            ..Self::default()
        };
        let group = conditions.participants;
        for (slot, location) in group.supports() {
            let card = deck.get(slot).context("参训卡槽越界")?;
            let position = Position { slot, location, island };
            let panel = cards.get(slot).context("参训词条槽位越界")?;
            let effects = resolve_card(deck, card, panel, conditions, position)?;
            let scale = if island {
                ISLAND_SCALE.get(location.unwrap_or(5)).context("岛训练设施越界")?
            } else {
                &[100; 6]
            };
            let shining = group.is_shining(slot);
            for (i, factor) in result.factors.iter_mut().enumerate() {
                result.flat[i] += effects.bonus[i];
                // 普通训练和岛合宿的六项倍率相同，逐项累加固定加成后只在首项汇总倍率。
                if result.shared_rates && i != 0 {
                    continue;
                }
                let at = |value: i32| value * scale[i] / 100;
                for part in effects.parts {
                    factor.training += at(part.training);
                    factor.motivation += at(part.motivation);
                    if shining && part.friendship > 0 {
                        push_effect(&mut factor.friendship, at(part.friendship))?;
                    }
                }
            }
            if shining {
                result.wisdom_recovery += effects.recovery;
            }
            if effects.failure_drop != 0 {
                push_effect(&mut result.failure_drops, effects.failure_drop)?;
            }
            if effects.cost_drop != 0 {
                push_effect(&mut result.cost_drops, effects.cost_drop)?;
            }
        }
        Ok(result)
    }

    fn rates(&self, i: usize) -> &Factors {
        &self.factors[if self.shared_rates { 0 } else { i }]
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
        for (i, &flat) in self.flat.iter().enumerate() {
            if base[i] == 0 {
                continue;
            }
            let bonuses = self.rates(i);
            let rate = growth.get(i).copied().unwrap_or(0);
            // 绝不调时同训干劲加成可超过 400%。实机下限未确认，离线按零倍率封底。
            let mood = (1000 + (motivation - 3) * (100 + bonuses.motivation)).max(0);
            let amount = base[i] + extras[i] + flat;
            let friendship = bonuses.friendship.as_slice();
            result[i] = numeric::lower(amount, rate, friendship, bonuses.training, heads, house, mood)?.min(100);
        }
        Ok(result)
    }

    pub(super) fn failure(&self, vital: i32, threshold: i32, bias: i32) -> Result<u8> {
        numeric::failure(vital, threshold, self.failure_drops.as_slice(), bias)
    }

    pub(super) fn vitality(&self, base: i32) -> Result<i32> {
        if base >= 0 {
            return Ok(if base == 0 { 0 } else { base + self.wisdom_recovery });
        }
        let mut amount = i128::from(base);
        let mut divisor = 1i128;
        for &drop in self.cost_drops.as_slice() {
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

struct Resolved {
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
    panel: &CardEffects,
    conditions: &TrainingConditions<'_>,
    position: Position,
) -> Result<Resolved> {
    let mut unique = panel.permanent.clone();
    if panel.unlocked {
        unique::resolve(card, deck, conditions, position, &mut unique)?;
    }
    // 岛训练按设施分别折算常规和固有的百分数。固定项与体力、失败率则在卡内合并。
    let effect = panel.regular.add(&unique);
    let part = |row: &CardTrainingEffect| Part {
        friendship: row.youqing.round() as i32,
        motivation: row.ganjing,
        training: row.xunlian,
    };
    Ok(Resolved {
        parts: [part(&panel.regular), part(&unique)],
        bonus: effect.bonus,
        recovery: effect.wiz_vital_bonus,
        failure_drop: (effect.fail_rate_drop * 100.0).round() as i32,
        cost_drop: (effect.vital_cost_drop * 100.0).round() as i32,
    })
}

#[cfg(test)]
mod tests;

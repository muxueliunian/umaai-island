//! 从行动前状态计算单卡固有。训练效果以百分数返回，基础加成直接计入对应属性。

use anyhow::{Context, Result, bail, ensure};
use umasim::game::{CardTrainingEffect, SupportCard};

use super::{Position, TrainingConditions};

// 同时检查卡表类型和原始参数。引擎对未知词条会静默跳过，需在调用前限定可用的目标。
pub(super) fn resolve(
    card: &SupportCard,
    deck: &[SupportCard],
    state: &TrainingConditions<'_>,
    position: Position,
    effect: &mut CardTrainingEffect,
) -> Result<()> {
    let kind = card.data.unique_effect_type;
    let params = card.data.unique_effect_param.as_slice();
    let (line, amount) = match (kind, params) {
        // 常驻、建局、面板揭示、落位与牵绊结算均不再给当次训练叠加词条。
        (0, &[])
        | (5, &[105, 10, 2, 0, 0, 0])
        | (12, &[112, 20, 0, 0, 0, 0])
        | (15, &[115, 14, 5, 0, 0, 0])
        | (18, &[118, 1, 60, 0, 0, 0])
        | (19, &[119, 50, 1, 60, 0, 0])
        | (22, &[121, 1, 2, 0, 0, 0])
        | (23, &[122, 19, 60, 0, 0, 0]) => return Ok(()),
        (
            1 | 2,
            &[
                101,
                0..=100,
                1..=8 | 30 | 31,
                1..=100,
                0..=8 | 28 | 30 | 33 | 41,
                0..=100,
            ],
        ) => {
            if card.friendship < params[1] {
                return Ok(());
            }
            effect.add_effect_line(params[2], params[3]);
            if params[4] != 0 {
                effect.add_effect_line(params[4], params[5]);
            }
            // 30137 卡表只保留第二组技能 Pt。主表第一组在满牵绊时同时生效。
            if card.card_id == 30137 && card.friendship >= 100 {
                ensure!(params == [101, 100, 30, 1, 0, 0], "卡 30137 的固有参数已改变");
                effect.add_effect_line(1, 10).add_effect_line(2, 15);
            }
            return Ok(());
        }
        // 直接给实级词条加固有。引擎的 calc_threshold_effect 会先重载突破档满级面板。
        (20, &[120, 1, threshold @ 0..=100, 1, 2, 0]) => {
            if card.friendship >= threshold {
                let mut counts = [0; 6];
                for support in deck {
                    let index = usize::try_from(support.card_type)?.min(5);
                    counts[index] += 1;
                }
                for (bonus, count) in effect.bonus.iter_mut().zip(counts) {
                    *bonus += count.min(2);
                }
            }
            return Ok(());
        }
        (21, &[103, required @ 1..=6, 8, value @ 1..=100, 0, 0]) => {
            let mut kinds = 0u32;
            for support in deck {
                ensure!((0..=6).contains(&support.card_type), "支援卡类型越界");
                kinds |= 1 << support.card_type;
            }
            let active = kinds.count_ones() >= required as u32;
            (8, if active { value } else { 0 })
        }
        (3, &[102, threshold @ 0..=100, value @ 1..=100, 0, 0, 0]) => {
            if position.island || card.friendship < threshold {
                return Ok(());
            }
            let train = position.location.context("非擅长位固有缺少训练格")?;
            ensure!(train < 5, "训练格越界");
            let on_specialty = i32::try_from(train)? == card.card_type;
            (8, if on_specialty { 0 } else { value })
        }
        (4, &[104, step, cap @ 1..=100, 0, 0, 0]) if step > 0 => {
            let fans = state.fans.unwrap_or_default();
            let steps = fans / u32::try_from(step)?;
            (8, i32::try_from(steps.min(u32::try_from(cap)?))?)
        }
        (6, &[106, limit, 1, per_training, 0, 0]) if limit > 0 && per_training > 0 => {
            let count = *state.friend_counts.get(position.slot).context("友情训练次数槽位越界")?;
            if position.island {
                return Ok(());
            }
            let stacks = i32::from(count).min(limit);
            (1, stacks.checked_mul(per_training).context("友情训练固有溢出")?)
        }
        (7, &[107, 1, 10, 30, 15, 5]) => {
            if !state.participants.is_shining(position.slot) {
                return Ok(());
            }
            ensure!((0..=state.max_vital).contains(&state.vital), "当前体力越界");
            if state.vital > 30 {
                return Ok(());
            }
            (1, 15)
        }
        (8, &[108, 8, start, rate, base, cap]) if start >= 0 && rate >= 0 && cap >= base => {
            // rate=75 表示每 1 点最大体力增加 0.75 个百分点，合计后截整。
            ensure!(state.max_vital >= start, "最大体力低于固有起点 {start}");
            let extra = i64::from(state.max_vital - start) * i64::from(rate) / 100;
            let percent = (i64::from(base) + extra).min(i64::from(cap));
            (8, i32::try_from(percent)?)
        }
        (9, &[109, 8, step, 0, 0, 0]) if step > 0 => {
            // 卡组牵绊包括本次未参训的支援，不含理事长、记者和额外 PJ。
            let mut total = 0;
            for support in deck {
                ensure!((0..=100).contains(&support.friendship), "支援牵绊越界");
                total += support.friendship;
            }
            (8, total / step)
        }
        (10, &[110, 8, per_card, 0, 0, 0]) if per_card > 0 => {
            // 岛训练按去重后的屋内外支援计数，包含自身和参训的塔克。此口径尚待实机核对。
            let count = i32::from(state.participants.support_count());
            (8, count.checked_mul(per_card).context("参训人数固有溢出")?)
        }
        (11, &[111, 8, per_level, 0, 0, 0]) if per_level > 0 => {
            let Some(level) = state.ordinary_level else {
                return Ok(());
            };
            let level = i32::try_from(level)?;
            (8, level.checked_mul(per_level).context("等级固有溢出")?)
        }
        (13, &[113, line @ (2 | 8 | 28), value, 0, 0, 0]) if value > 0 => {
            let active = state.participants.shining_count() > 0;
            (line, if active { value } else { 0 })
        }
        (14, &[114, 8, step, full, 0, 0]) if step > 0 && full >= 0 => {
            ensure!((0..=state.max_vital).contains(&state.vital), "当前体力越界");
            // 每少满一档才扣减。最大体力增加不改变满额基准 100。
            let missing = 100 - state.vital.min(100);
            (8, full - missing / step)
        }
        (16, &[116, category, line @ 3..=8, per_skill, limit, 0]) if per_skill > 0 && limit > 0 => {
            let count = state.learned_skills.count(category)?.min(limit);
            (line, count.checked_mul(per_skill).context("已学技能固有溢出")?)
        }
        (17, &[117, 8, 25, 20, 0, 0]) | (24.., _) => return Ok(()),
        _ => bail!("卡 {} 的固有类型 {kind} 与训练参数 {params:?} 不匹配", card.card_id),
    };
    effect.add_effect_line(line, amount);
    Ok(())
}

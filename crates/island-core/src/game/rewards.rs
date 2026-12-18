//! 训练和事件共用的五维原值换算。每笔独立奖励各自经过 1200 分界和上限。

use anyhow::{Context, Result, ensure};

use super::IslandGame;

/// 单层正增量跨 1200 后折半，负增量直接扣原值。封顶后超过 1200 的原值向下归偶。
pub(crate) fn apply_layer(before: i32, limit: i32, gain: i32) -> Result<i32> {
    ensure!((0..=limit).contains(&before), "属性或上限越界");
    let after = if gain <= 0 {
        before.saturating_add(gain).max(0)
    } else {
        let below = gain.min((1200 - before).max(0));
        let above = gain - below;
        let over = if above > 0 { (above / 2).max(1) * 2 } else { 0 };
        before.saturating_add(below).saturating_add(over).min(limit)
    };
    Ok(if after > 1200 { after - after % 2 } else { after })
}

impl IslandGame {
    /// 结算一笔独立事件。五维使用折半前的增量，技能 Pt 不折半。
    pub(super) fn award_stats(&mut self, gain: [i32; 6]) -> Result<()> {
        let uma = &mut self.base.uma;
        let mut next = uma.five_status;
        for (i, value) in next.iter_mut().enumerate() {
            *value = apply_layer(*value, uma.five_status_limit[i], gain[i])?;
        }
        let pt = uma.skill_pt.checked_add(gain[5]).context("事件技能 Pt 溢出")?;
        ensure!(gain[5] >= 0, "事件奖励的技能 Pt 不能为负");
        uma.five_status = next;
        uma.skill_pt = pt;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn losses_and_odd_limits_keep_only_visible_points() -> Result<()> {
        for (before, gain, expected) in [
            (3, -5, 0),
            (1199, 5, 1204),
            (1200, 1, 1202),
            (1202, -5, 1197),
            (1210, -5, 1204),
            (1210, 21, 1220),
        ] {
            assert_eq!(apply_layer(before, 1221, gain)?, expected);
        }
        Ok(())
    }
}

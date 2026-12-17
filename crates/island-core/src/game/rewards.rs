//! 训练和事件共用的五维原值换算。每笔独立奖励各自经过 1200 分界和上限。

use anyhow::{Context, Result, ensure};

use super::IslandGame;

/// 按单层正增量换算跨 1200 的部分，返回封顶后的引擎原值。起点越界或增量为负时返回错误。
pub(super) fn apply_layer(before: i32, limit: i32, gain: i32) -> Result<i32> {
    ensure!((0..=limit).contains(&before) && gain >= 0, "属性或上限越界");
    let below = gain.min((1200 - before).max(0));
    let above = gain - below;
    let over = if above > 0 { (above / 2).max(1) * 2 } else { 0 };
    Ok(before.saturating_add(below).saturating_add(over).min(limit))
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

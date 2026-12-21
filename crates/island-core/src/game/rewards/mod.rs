//! 训练和事件共用的属性与角色状态结算。五维奖励逐笔应用 1200 分界和上限。

mod status;

use anyhow::{Context, Result, ensure};

use super::IslandGame;
pub(super) use status::TrainerEffects;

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
    Ok(settled_status(after))
}

fn settled_status(raw: i32) -> i32 {
    if raw > 1200 { raw - raw % 2 } else { raw }
}

impl IslandGame {
    /// 直接习得回复技能时一并结算技能分与固有条件计数，不消耗技能 Pt。
    pub(super) fn award_recovery_skills(&mut self, count: u16, score: i32) -> Result<()> {
        let recovery = self
            .learned_skills
            .recovery
            .checked_add(count)
            .context("回复技能数量溢出")?;
        self.base.uma.skill_score = self.base.uma.skill_score.checked_add(score).context("已学技能分溢出")?;
        self.learned_skills.recovery = recovery;
        Ok(())
    }

    /// 返回速、耐、力、根、智在当前上限下能结算到的最高原值。
    /// 超过 1200 的奇数上限向下归偶，保留局面中的原始上限。
    #[must_use]
    pub fn reachable_status_limits(&self) -> [i32; 5] {
        self.base.uma.five_status_limit.map(settled_status)
    }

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
    fn reachable_limits_match_saturated_rewards_without_changing_raw_state() -> Result<()> {
        let mut game = crate::game::test_game()?;
        game.base.uma.five_status_limit = [1199, 1200, 1201, 1202, 2737];
        game.base.uma.five_status = [1198, 1200, 1200, 1200, 2734];
        let before = game.clone();
        let caps = game.reachable_status_limits();
        assert_eq!(caps, [1199, 1200, 1200, 1202, 2736]);
        assert_eq!(game, before);
        assert!(game.base.uma.five_status[4] < caps[4]);
        game.award_stats([10, 10, 10, 10, 10, 0])?;
        assert_eq!(game.base.uma.five_status, caps);
        assert_eq!(game.base.uma.five_status_limit, before.base.uma.five_status_limit);
        game.base.uma.five_status_limit = [2736, 2245, 2244, 1202, 2737];
        assert_eq!(game.reachable_status_limits(), [2736, 2244, 2244, 1202, 2736]);
        Ok(())
    }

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

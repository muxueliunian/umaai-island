//! 由引擎当前回合、育成马赛历和已赛记录判断比赛行动。

use anyhow::{Result, ensure};
use umaai_core::race_grades::RACE_TABLE_LEN;
use umasim::game::base::BaseGame;

use crate::MAX_TURN;

/// 夏合宿和 URA 均使用岛合宿指令。比赛日仍须按赛历判断。
pub(super) fn camp(day: u8) -> bool {
    matches!(day, 37..=40 | 61..=64 | 73..=78)
}

/// 普通岛训练可用的日历区间。另须检查持券与当回合指令。
pub(super) fn island_day(day: u8) -> bool {
    (3..=72).contains(&day) && !camp(day)
}

/// 当前行动回合的比赛限制。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Schedule {
    /// 没有可报比赛。
    None,
    /// 可自行选择是否参赛。
    Optional,
    /// 为满足区间内的等级与场次要求，本回合须参加自选比赛。
    Required,
    /// 育成马的固定目标赛。
    Target,
    /// URA 的三场比赛之一。
    Final,
}

impl Schedule {
    /// 按引擎零基回合查询 T1–78 的赛程。目标赛优先于同回合的自选比赛。
    pub(super) fn current(base: &BaseGame) -> Result<Self> {
        ensure!((0..=MAX_TURN).contains(&base.turn), "引擎回合越界");
        if base.uma.is_race_turn(base.turn) {
            return Ok(if base.turn < RACE_TABLE_LEN as i32 {
                Self::Target
            } else {
                Self::Final
            });
        }
        if !base.can_self_race() {
            return Ok(Self::None);
        }
        let Some(goal) = base.uma.find_free_race(base.turn) else {
            return Ok(Self::Optional);
        };
        // 无等级的区间也用于表示粉丝数和分支目标，无法仅凭已赛场次推断必须参赛。
        if goal.grade.is_none() || !goal.mask.contains_turn(base.turn) {
            return Ok(Self::Optional);
        }
        let need = goal.count.saturating_sub(base.uma.count_free_race(goal));
        let later = (base.turn + 1..=goal.end_turn as i32)
            .filter(|&turn| goal.mask.contains_turn(turn) && !base.uma.is_race_turn(turn))
            .count() as u32;
        Ok(if need > later { Self::Required } else { Self::Optional })
    }
}

#[cfg(test)]
mod tests {
    use umaai::Config;
    use umaai_core::Data;

    use super::*;
    use crate::testing;

    fn career(id: u32) -> Result<BaseGame> {
        let dir = testing::data_dir();
        let data = Data::init(&dir)?;
        let cfg = Config::load_from_data_root(&dir, None)?;
        BaseGame::new(
            id,
            &[],
            cfg.inherit(),
            data.consts.five_status_limit_base,
            cfg.race_grades()?,
        )
    }

    fn at(base: &mut BaseGame, day: i32) -> Result<Schedule> {
        base.turn = day - 1;
        Schedule::current(base)
    }

    #[test]
    fn career_targets_follow_the_trainee_and_finals_are_shared() -> Result<()> {
        for (id, targets) in [
            (100101, &[12, 27, 34, 44, 56, 70, 72][..]),
            (102902, &[12, 23, 31, 34, 38, 44, 54, 57, 69, 70][..]),
        ] {
            let mut base = career(id)?;
            for day in 1..=78 {
                let expected = if targets.contains(&day) {
                    Schedule::Target
                } else if matches!(day, 74 | 76 | 78) {
                    Schedule::Final
                } else if (14..=72).contains(&day) {
                    Schedule::Optional
                } else {
                    Schedule::None
                };
                assert_eq!(at(&mut base, day)?, expected, "{id} T{day}");
            }
        }
        Ok(())
    }

    #[test]
    fn fan_deadline_does_not_force_a_race() -> Result<()> {
        let mut base = career(100201)?;
        assert!(at(&mut base, 0).is_err());
        assert!(at(&mut base, 79).is_err());
        assert_eq!(at(&mut base, 13)?, Schedule::None);
        assert_eq!(at(&mut base, 14)?, Schedule::Optional);
        assert_eq!(at(&mut base, 27)?, Schedule::Optional);
        assert_eq!(at(&mut base, 29)?, Schedule::Target);
        Ok(())
    }

    #[test]
    fn empty_grade_table_excludes_only_optional_races() -> Result<()> {
        let mut base = career(100101)?;
        base.race_grades = vec![0; RACE_TABLE_LEN].into();
        assert_eq!(at(&mut base, 14)?, Schedule::None);
        assert_eq!(at(&mut base, 27)?, Schedule::Target);
        assert_eq!(at(&mut base, 74)?, Schedule::Final);
        Ok(())
    }

    #[test]
    fn oguri_needs_two_g1_starts_and_earlier_starts_free_up_later_turns() -> Result<()> {
        let mut base = career(100601)?;
        assert_eq!(at(&mut base, 24)?, Schedule::Optional);
        assert_eq!(at(&mut base, 57)?, Schedule::Optional);
        assert_eq!(at(&mut base, 58)?, Schedule::Optional);
        base.uma.set_race(58 - 1); // G2 不计入 G1 场次。
        assert_eq!(at(&mut base, 59)?, Schedule::Required);
        base.uma.set_race(51 - 1);
        assert_eq!(at(&mut base, 59)?, Schedule::Optional);
        assert_eq!(at(&mut base, 60)?, Schedule::Required);
        base.uma.set_race(59 - 1);
        assert_eq!(at(&mut base, 60)?, Schedule::Optional);
        Ok(())
    }

    #[test]
    fn digital_counts_only_the_remaining_g1_opportunities() -> Result<()> {
        let mut base = career(101901)?;
        assert_eq!(at(&mut base, 56)?, Schedule::Optional);
        for day in [57, 59, 60] {
            assert_eq!(at(&mut base, day)?, Schedule::Required);
            base.uma.set_race(day - 1);
            if day == 57 {
                assert_eq!(at(&mut base, 58)?, Schedule::Optional);
            }
        }
        assert_eq!(at(&mut base, 61)?, Schedule::Optional);
        Ok(())
    }
}

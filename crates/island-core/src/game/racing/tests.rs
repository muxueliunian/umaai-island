use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::test_game;

mod obligations;
mod online;

// 跳过待测区间前的行动，只登记建设和已到期的粉丝数。待测比赛走报名及 End 实结。
fn advance(game: &mut IslandGame, day: u8, stage: Stage) -> Result<()> {
    let mut rng = StdRng::seed_from_u64(34);
    while game.day()? != day || game.stage != stage {
        let current = game.day()?;
        assert!(current <= day);
        if game.stage == Stage::Train {
            if let Some(Deadline::Fans(fans)) = goals::deadline(game.taiwan_training, game.uma.uma_id, current)? {
                game.set_fan_count(current, fans)?;
            }
            game.record_action(current, 0, false)?;
        } else {
            game.run_stage(&RandomTrainer, &mut rng)?;
        }
        assert!(game.next(), "T{current} {:?}", game.stage);
    }
    Ok(())
}

fn panel(uma: u32, day: u8) -> Result<IslandGame> {
    let template = test_game()?;
    let mut game = IslandGame::newgame(
        uma,
        &[300194, 302574],
        template.base.inherit.clone(),
        &template.races.original_grades,
        template.data.clone(),
    )?;
    game.set_rule_master(23);
    advance(&mut game, day, Stage::Train)?;
    Ok(game)
}

/// 自选赛及终盘分支测试面板。终盘保留 T65 赠券，并满足区间场数和粉丝条件。
pub(crate) fn test_race_panel(uma: u32, day: u8) -> Result<IslandGame> {
    if (uma, day) == (102902, 20) {
        let mut game = panel(uma, day)?;
        game.set_race_entries(day, &[633, 649])?;
        game.set_fan_count(day, 350)?;
        return Ok(game);
    }
    ensure!((65..=72).contains(&day), "需要 T65–72 的行动面板");
    let mut game = match uma {
        106201 => {
            let mut game = panel(uma, 23)?;
            // 模拟已提升到 B 的英里适性，保证本场能报名并满足前期限期。
            game.set_race_aptitudes(Aptitudes {
                ground: [7, 1],
                distance: [1, 6, 7, 7],
                style: [7; 4],
            })?;
            game.set_fan_count(23, 1_000)?;
            game.set_race_entries(23, &[623])?;
            enter(&mut game, Action::Race)?;
            finish(&mut game)?;
            assert!(game.next());
            advance(&mut game, day, Stage::Train)?;
            game
        }
        108101 => panel(uma, day)?,
        _ => bail!("缺少此衣装的终盘分支夹具"),
    };
    game.set_fan_count(day, 100_000)?;
    Ok(game)
}

fn enter(game: &mut IslandGame, action: Action) -> Result<()> {
    game.ensure_action(&action)?;
    game.enter_race(&action)?;
    assert!(game.next());
    assert_eq!(game.stage, Stage::End);
    Ok(())
}

fn finish(game: &mut IslandGame) -> Result<()> {
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(90))
}

fn optional_ids(game: &IslandGame) -> Result<Vec<u32>> {
    Ok(game.optional_races()?.iter().map(|race| race.id).collect())
}

#[test]
fn projection_reserves_conditional_and_fixed_goals_then_ura_without_drawing() -> Result<()> {
    let mut game = test_race_panel(106201, 69)?;
    let before = game.clone();
    assert_eq!(game.eval_state().tickets, 2);
    for day in 69..=78 {
        assert_eq!(game.projected_goal_race(day)?, matches!(day, 70 | 72 | 74 | 76 | 78));
    }
    for day in [0, 68, 79, usize::MAX] {
        assert!(game.projected_goal_race(day).is_err());
    }
    assert_eq!(game, before);
    advance(&mut game, 70, Stage::Train)?;
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    game.set_target_branch(70, None)?;
    assert!(!game.projected_goal_race(70)?);
    assert!(game.projected_goal_race(72)?);
    Ok(())
}

#[test]
fn projection_uses_only_the_first_unskipped_date_of_a_goal() -> Result<()> {
    let mut game = test_race_panel(108101, 68)?;
    let before = game.clone();
    assert!(game.projected_goal_race(69)?);
    assert!(!game.projected_goal_race(71)?);
    assert_eq!(game, before);
    advance(&mut game, 69, Stage::Train)?;
    assert!(game.projected_goal_race(69)?);
    assert!(!game.projected_goal_race(71)?);
    let mut skipped = game.clone();
    skipped.set_target_branch(69, None)?;
    assert!(!skipped.projected_goal_race(69)?);
    assert!(skipped.projected_goal_race(71)?);
    advance(&mut skipped, 71, Stage::Train)?;
    assert_eq!(skipped.list_actions()?, [Action::TargetRace]);

    game.set_target_branch(69, Some(1114))?;
    assert!(game.projected_goal_race(69)?);
    assert!(!game.projected_goal_race(70)?);
    assert!(!game.projected_goal_race(71)?);
    enter(&mut game, Action::TargetRace)?;
    finish(&mut game)?;
    assert!(game.next());
    assert!(!game.projected_goal_race(71)?);
    Ok(())
}

#[test]
fn same_day_targets_have_distinct_entry_and_placement_requirements() -> Result<()> {
    let mut game = panel(113501, 44)?;
    assert_eq!(game.target_branches()?, [168, 76]);
    // 夹具只补到 T29 粉丝限期，跳过了 T31 和 T34 的比赛。
    assert_eq!(game.view().fans, Some(5000));
    assert!(!game.has_enough_fans()?);
    assert!(game.list_actions().is_err());
    game.set_fan_count(44, 7500)?;
    let before = game.clone();
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    assert!(game.set_target_branch(44, None).is_err());
    assert!(game.set_target_branch(45, Some(168)).is_err());
    assert!(game.set_target_branch(44, Some(167)).is_err());
    assert!(game.set_target_race_grade(44, 1).is_err());
    assert_eq!(game, before);

    // 两场均可报名时沿用目标顺序，不按节目编号排序。
    game.set_fan_count(44, 20_000)?;
    assert_eq!(game.target_programs()?, [(168, 3), (76, 2)]);
    assert_eq!(game.prepare_entry(44, &Action::TargetRace)?.program.id, 168);

    for (id, other, max_rank, fans) in [(168, 76, 3, 7500), (76, 168, 2, 20_000)] {
        let mut branch = game.clone();
        branch.set_target_branch(44, Some(id))?;
        assert_eq!(branch.target_programs()?, [(id, max_rank)]);
        branch.set_fan_count(44, fans - 1)?;
        let before = branch.clone();
        assert!(branch.enter_race(&Action::TargetRace).is_err());
        assert!(branch.set_target_branch(44, Some(other)).is_err());
        assert_eq!(branch, before);
        branch.set_fan_count(44, fans)?;
        assert_eq!(branch.list_actions()?, [Action::TargetRace]);
        enter(&mut branch, Action::TargetRace)?;
        finish(&mut branch)?;
        assert_eq!(branch.last_race().map(|r| (r.program_id, r.rank)), Some((id, 1)));
        assert_eq!(branch.career_failure(), None);
    }
    Ok(())
}

#[test]
fn observed_grade_and_selected_program_must_agree_in_either_order() -> Result<()> {
    let mut game = panel(113201, 31)?;
    assert_eq!(game.target_branches()?, [162, 205]);
    let before = game.clone();
    assert!(game.set_target_branch(31, None).is_err());
    assert!(game.set_target_race_grade(31, 2).is_err());
    assert_eq!(game, before);

    let mut open = game.clone();
    open.set_target_race_grade(31, 4)?;
    let before = open.clone();
    assert!(open.set_target_branch(31, Some(162)).is_err());
    assert!(open.set_target_race_grade(31, 1).is_err());
    assert_eq!(open, before);
    open.set_target_branch(31, Some(205))?;
    assert_eq!(open.target_programs()?, [(205, 1)]);

    game.set_target_branch(31, Some(162))?;
    let before = game.clone();
    assert!(game.set_target_race_grade(31, 4).is_err());
    assert_eq!(game, before);
    game.set_target_race_grade(31, 1)?;
    assert_eq!(game.target_programs()?, [(162, 5)]);
    Ok(())
}

#[test]
fn alternate_dates_require_one_target_and_leave_the_intervening_day_free() -> Result<()> {
    let mut early = panel(108101, 69)?;
    early.set_fan_count(69, 12_000)?;
    assert_eq!(early.target_branches()?, [1025, 1111, 1114, 1117]);
    let mut late = early.clone();
    assert!(early.set_target_branch(69, Some(20002)).is_err());
    assert_eq!(early, late);
    early.set_target_branch(69, Some(1114))?;
    enter(&mut early, Action::TargetRace)?;
    finish(&mut early)?;
    assert!(early.next());
    advance(&mut early, 71, Stage::Train)?;
    let before = early.clone();
    assert!(early.set_target_branch(71, Some(80)).is_err());
    assert_eq!(early, before);
    early.set_target_branch(71, None)?;
    assert!(early.target_programs()?.is_empty());

    late.set_target_branch(69, None)?;
    assert!(late.target_programs()?.is_empty());
    advance(&mut late, 70, Stage::Train)?;
    assert!(late.target_branches()?.is_empty());
    assert!(late.target_programs()?.is_empty());
    advance(&mut late, 71, Stage::Train)?;
    let before = late.clone();
    assert!(late.set_target_branch(71, None).is_err());
    assert_eq!(late, before);
    late.set_target_branch(71, Some(80))?;
    assert_eq!(late.target_programs()?, [(80, 1)]);
    Ok(())
}

#[test]
fn skipped_target_uses_optional_placement_without_affecting_other_dates() -> Result<()> {
    let mut game = panel(109201, 59)?;
    game.set_race_aptitudes(Aptitudes {
        ground: [1; 2],
        distance: [1; 4],
        style: [7; 4],
    })?;
    let target = game.race_fans_preview(59, 73)?;
    let next = game.race_fans_preview(60, 74)?;
    game.set_target_branch(59, None)?;
    assert!(game.race_fans_preview(59, 73)? < target);
    assert_eq!(game.race_fans_preview(60, 74)?, next);
    Ok(())
}

#[test]
fn conditional_race_does_not_replace_the_next_fixed_target() -> Result<()> {
    let mut game = panel(109201, 59)?;
    game.set_fan_count(59, 20_000)?;
    assert_eq!(game.target_branches()?, [73]);
    let mut taken = game.clone();
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    assert_eq!(game, taken);
    taken.set_target_branch(59, Some(73))?;
    assert_eq!(taken.target_programs()?, [(73, 3)]);
    game.set_target_branch(59, None)?;
    assert!(game.target_programs()?.is_empty());
    advance(&mut game, 60, Stage::Train)?;
    assert_eq!(game.target_programs()?, [(74, 1)]);
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    Ok(())
}

#[test]
fn fan_deadline_stops_only_below_threshold() -> Result<()> {
    for (fans, failure) in [
        (None, None),
        (Some(2999), Some(CareerFailure::Fans)),
        (Some(3000), None),
    ] {
        let mut game = panel(109001, 23)?;
        if let Some(n) = fans {
            game.set_fan_count(23, n)?;
        } else {
            game.fans = None;
        }
        game.record_action(23, 0, false)?;
        assert!(game.next());
        finish(&mut game)?;
        assert_eq!(game.view().fans, fans);
        assert_eq!(game.career_failure(), failure);
        assert_eq!(game.next(), failure.is_none());
        if failure.is_some() {
            let stopped = game.clone();
            game.on_simulation_end(&RandomTrainer, &mut StdRng::seed_from_u64(3))?;
            assert_eq!(game, stopped);
            assert!(!game.base.events.contains_key(&5011));
        }
    }
    Ok(())
}

#[test]
fn special_deadline_without_a_numeric_requirement_does_not_block() -> Result<()> {
    let mut game = panel(109301, 42)?;
    game.set_target_branch(42, None)?;
    game.set_fan_count(42, 60_000)?;
    game.record_action(42, 0, false)?;
    assert!(game.next());
    finish(&mut game)?;
    assert_eq!(game.career_failure(), None);
    assert!(game.next());
    Ok(())
}

#[test]
fn forced_races_count_new_fans_before_the_next_island_training() -> Result<()> {
    let mut game = panel(108901, 44)?;
    game.set_fan_count(44, 14_000)?;
    game.record_action(44, 300, false)?;
    assert!(game.next());
    finish(&mut game)?;

    // 截至 T47 须有三场 G3 以上前三。T46 要求 25,000 粉丝，须计入 T45 的赛后增量。
    let before = game.clone();
    let through_deadline = game.forced_development_before_training(47)?;
    let through_review = game.forced_development_before_training(48)?;
    assert_eq!(game, before);

    let mut development = 0;
    for day in 45..=47 {
        advance(&mut game, day, Stage::Train)?;
        assert_eq!(game.list_actions()?, [Action::Race]);
        enter(&mut game, Action::Race)?;
        finish(&mut game)?;
        development += u32::from(game.last_race().context("缺少限期赛果")?.development);
    }
    advance(&mut game, 48, Stage::Train)?;
    assert!(game.list_actions()?.contains(&Action::IslandTrain));
    assert_eq!(through_deadline, (development, None));
    assert_eq!(through_review, (development, Some(48)));
    Ok(())
}

#[test]
fn required_g1_placements_use_actual_grade_rank_and_interval() -> Result<()> {
    // T48 的 G1 胜利早于区间。T57 的 G1 第四和 T58 的 G2 胜利也不计入两次 G1 前三。
    let mut game = panel(100601, 48)?;
    game.set_fan_count(48, 25_000)?;
    enter(&mut game, Action::TargetRace)?;
    finish(&mut game)?;
    assert!(game.next());
    for (day, id, rank) in [(57, 5, 4), (58, 17, 1)] {
        advance(&mut game, day, Stage::Train)?;
        assert_eq!(game.race_schedule(day)?.timing, Schedule::Optional);
        game.set_race_entries(day, &[id])?;
        enter(&mut game, Action::Race)?;
        finish(&mut game)?;
        game.races.history.last_mut().context("测试赛果")?.rank = rank;
        assert!(game.next());
    }
    advance(&mut game, 59, Stage::Train)?;
    assert_eq!(game.race_schedule(59)?.timing, Schedule::Required);
    game.set_race_entries(59, &[93, 73])?;
    assert_eq!(optional_ids(&game)?, [73]);
    assert_eq!(game.list_actions()?, [Action::Race]);
    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    assert_eq!(game.last_race().map(|r| r.program_id), Some(73));
    game.races.history.last_mut().context("G1")?.rank = 3;
    assert!(game.next());
    advance(&mut game, 60, Stage::Train)?;
    assert_eq!(game.race_schedule(60)?.timing, Schedule::Required);
    game.set_race_entries(60, &[74])?;
    enter(&mut game, Action::Race)?;
    for (rank, failure) in [(3, None), (4, Some(CareerFailure::Placements))] {
        let mut branch = game.clone();
        finish(&mut branch)?;
        branch.races.history.last_mut().context("G1")?.rank = rank;
        branch.check_race_deadline(60)?;
        assert_eq!(branch.race_history().len(), 5);
        assert_eq!(branch.career_failure(), failure);
        assert_eq!(branch.next(), failure.is_none());
    }
    Ok(())
}

#[test]
fn pre_open_wins_count_but_a_g1_runner_up_still_needs_one_win() -> Result<()> {
    let mut game = panel(104601, 20)?;
    // T20 是泥地短距胜利。T24 和 T25 按已提升到 B 的草地适性出赛。
    game.set_race_aptitudes(Aptitudes {
        ground: [6, 7],
        distance: [6, 7, 7, 3],
        style: [7; 4],
    })?;
    game.set_race_filter(20, 3)?;
    game.set_fan_count(20, 350)?;
    game.set_race_entries(20, &[1036])?;
    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    assert_eq!(game.last_race().map(|r| r.grade), Some(700));
    assert!(game.next());
    advance(&mut game, 24, Stage::Train)?;
    game.set_race_entries(24, &[625])?;
    enter(&mut game, Action::Race)?;
    for (rank, timing) in [(1, Schedule::Optional), (2, Schedule::Required)] {
        let mut branch = game.clone();
        finish(&mut branch)?;
        branch.races.history.last_mut().context("G1")?.rank = rank;
        assert!(branch.next());
        advance(&mut branch, 25, Stage::Train)?;
        assert_eq!(branch.race_schedule(25)?.timing, timing);
        if timing == Schedule::Required {
            branch.set_race_entries(25, &[178])?;
            assert_eq!(branch.list_actions()?, [Action::Race]);
            let mut weak = branch.clone();
            weak.set_race_aptitudes(Aptitudes {
                ground: [3, 7],
                distance: [6, 7, 7, 3],
                style: [7; 4],
            })?;
            assert_eq!(weak.race_schedule(25)?.timing, Schedule::Optional);
            assert_eq!(weak.race_preview(&Action::Race)?.obligation_fraction, 0.0);
            enter(&mut weak, Action::Race)?;
            finish(&mut weak)?;
            assert_eq!(weak.last_race().map(|r| r.rank), Some(9));
            assert_eq!(weak.career_failure(), Some(CareerFailure::Placements));
            enter(&mut branch, Action::Race)?;
            finish(&mut branch)?;
            assert_eq!(branch.career_failure(), None);
        }
    }
    Ok(())
}

#[test]
fn optional_entry_prefers_grade_then_id_without_reordering_the_list() -> Result<()> {
    let mut game = panel(100101, 24)?;
    game.set_fan_count(24, 1_000)?;
    game.set_race_filter(24, 1)?;
    game.set_race_entries(24, &[1107, 652, 625])?;
    assert_eq!(optional_ids(&game)?, [625, 652, 1107]);
    assert_eq!(game.prepare_entry(24, &Action::Race)?.program.id, 625);

    game.set_race_entries(24, &[1107, 652])?;
    let before = game.clone();
    assert_eq!(optional_ids(&game)?, [652, 1107]);
    assert_eq!(game.prepare_entry(24, &Action::Race)?.program.id, 1107);
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn optional_entry_accepts_missing_offers_and_fans_but_respects_known_constraints() -> Result<()> {
    let mut game = panel(109001, 20)?;
    assert_eq!(game.view().fans, Some(0));
    assert!(game.optional_races()?.is_empty());
    let mut missing_fans = game.clone();
    missing_fans.fans = None;
    missing_fans.set_race_entries(20, &[633])?;
    enter(&mut missing_fans, Action::Race)?;
    finish(&mut missing_fans)?;
    assert_eq!(missing_fans.last_race().map(|r| r.program_id), Some(633));

    game.set_fan_count(20, 349)?;
    assert!(optional_ids(&game)?.is_empty());
    game.set_fan_count(20, 350)?;
    assert_eq!(optional_ids(&game)?, [633, 649, 650]);
    game.set_race_filter(20, 1)?;
    assert_eq!(optional_ids(&game)?, [633, 649, 650, 1036]);
    let before = game.clone();
    assert!(game.list_actions()?.contains(&Action::Race));
    assert!(game.set_race_filter(20, 0).is_err());
    assert!(game.set_race_filter(20, 9).is_err());
    assert!(game.set_race_entries(20, &[633, 633]).is_err());
    assert!(game.set_race_entries(20, &[623]).is_err());
    assert!(game.set_race_entries(20, &[0]).is_err());
    assert_eq!(game, before);

    // 短距离适性恰好为 4，1036 仅因泥地适性不足被排除。
    game.set_race_filter(20, 4)?;
    assert_eq!(optional_ids(&game)?, [633, 649, 650]);
    game.set_race_entries(20, &[])?;
    assert!(optional_ids(&game)?.is_empty());
    assert!(!game.list_actions()?.contains(&Action::Race));
    game.set_race_entries(20, &[1036, 649])?;
    assert_eq!(optional_ids(&game)?, [649]);
    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    assert_eq!(game.last_race().map(|r| r.program_id), Some(649));
    assert_eq!(game.base.events.get(&4104), Some(&1));
    assert_eq!(game.last_race().map(|r| r.grade), Some(400));
    assert!(game.next());
    advance(&mut game, 21, Stage::Train)?;
    assert!(!optional_ids(&game)?.is_empty());
    Ok(())
}

#[test]
fn low_aptitudes_scale_the_same_entry_in_preview_and_settlement() -> Result<()> {
    let game = test_race_panel(102902, 20)?;
    assert_eq!(game.fan_shortfall()?, 650);
    for (ground, distance, rank, fans, pt, stats) in [
        (7, 6, 1, 3349, 38, 8),
        (5, 7, 3, 837, 9, 2),
        (7, 4, 4, 502, 5, 1),
        (3, 7, 9, 200, 2, 0),
    ] {
        let mut branch = game.clone();
        branch.set_race_aptitudes(Aptitudes {
            ground: [ground; 2],
            distance: [distance; 4],
            style: [1; 4],
        })?;
        assert_eq!(branch.optional_races()?.is_empty(), rank > 1);
        branch.set_race_filter(20, 1)?;
        let preview = branch.race_preview(&Action::Race)?;
        assert_eq!(preview.tier, Some(3));
        assert_eq!(preview.fans, fans);
        assert_eq!(branch.race_fans_preview(20, 633)?, fans);
        assert_eq!(preview.development, game.race_development_preview(&Action::Race)?);
        let before = branch.uma().clone();
        enter(&mut branch, Action::Race)?;
        finish(&mut branch)?;
        let record = branch.last_race().context("自选赛未结算")?;
        assert_eq!((record.program_id, record.rank, record.fans), (633, rank, 350 + fans));
        assert_eq!(record.development, preview.development);
        assert_eq!(branch.uma().skill_pt - before.skill_pt, pt);
        let total = |values: &[i32; 5]| values.iter().sum::<i32>();
        assert_eq!(total(&branch.uma().five_status) - total(&before.five_status), stats);
    }
    Ok(())
}

#[test]
fn default_b_filter_blocks_g_ground_and_g1_distance_before_entry() -> Result<()> {
    for (day, id) in [(20, 1036), (56, 4)] {
        let mut game = panel(109001, day)?;
        game.set_fan_count(day, 100_000)?;
        assert_eq!(game.race_aptitudes()?, ([7, 1], [4, 7, 7, 1]));
        game.set_race_entries(day, &[id])?;
        let before = game.clone();
        assert!(game.optional_races()?.is_empty());
        assert!(!game.list_actions()?.contains(&Action::Race));
        assert!(game.race_development_preview(&Action::Race).is_err());
        assert!(game.enter_race(&Action::Race).is_err());
        assert_eq!(game, before);
        game.set_race_filter(day, 1)?;
        assert_eq!(optional_ids(&game)?, [id]);
        assert!(game.list_actions()?.contains(&Action::Race));
    }
    Ok(())
}

#[test]
fn fan_shortfall_checks_deadlines_and_the_next_fixed_target_without_drawing() -> Result<()> {
    let mut game = panel(102902, 20)?;
    let before = game.clone();
    assert_eq!(game.fan_shortfall()?, 1_000);
    assert_eq!(game, before);
    game.set_fan_count(20, 1_001)?;
    assert_eq!(game.fan_shortfall()?, 0);
    game.fans = None;
    assert_eq!(game.fan_shortfall()?, 0);
    assert!(panel(109001, 20)?.fan_shortfall()? >= 3_000);
    Ok(())
}

#[test]
fn fan_shortfall_matches_daily_checks_across_deadlines_branches_and_ura() -> Result<()> {
    fn daily_requirement(game: &IslandGame) -> Result<u32> {
        let mut required = 0;
        for day in game.day()?..=72 {
            if let Some(Deadline::Fans(count)) = goals::deadline(game.taiwan_training, game.uma.uma_id, day)? {
                required = required.max(count);
            }
            let mut thresholds = Vec::new();
            for target in game.race_targets(day)? {
                if target.determine_race == 0 {
                    thresholds.push(game.program(target.program)?.need_fans);
                }
            }
            if let Some(minimum) = thresholds.into_iter().min() {
                return Ok(required.max(minimum));
            }
        }
        Ok(required)
    }

    let mut game = test_game()?;
    // 105201 有连续粉丝限期和多场固定目标，108101 的末期只剩条件目标。
    for (taiwan, uma) in [(false, 105201), (true, 108101), (false, 109201), (true, 109001)] {
        game.taiwan_training = taiwan;
        game.base.uma.uma_id = uma;
        for day in 1..=78 {
            game.base.turn = day - 1;
            let required = daily_requirement(&game)?;
            for fans in [0, required.saturating_sub(1), required, required + 1] {
                game.fans = Some(fans);
                let expected = required.saturating_sub(fans);
                assert_eq!(game.fan_shortfall()?, expected, "{uma} T{day} fans={fans}");
            }
        }
    }

    // 用缺失衣装确认空窗口和未知粉丝不会读取目标路线。
    game.base.uma.uma_id = 0;
    game.base.turn = 72;
    assert_eq!(game.fan_shortfall()?, 0);
    game.base.turn = 71;
    assert!(game.fan_shortfall().is_err());
    game.fans = None;
    assert_eq!(game.fan_shortfall()?, 0);
    Ok(())
}

#[test]
fn caller_limits_survive_filter_changes_and_respect_the_actual_calendar() -> Result<()> {
    let template = test_game()?;
    let mut limits = [1; 78];
    limits[11] = 0;
    limits[19] = 0;
    limits[20] = 4;
    limits[22] = 2;
    let build = |grades: &[i32]| {
        IslandGame::newgame(
            109001,
            &[300194, 302574],
            template.base.inherit.clone(),
            grades,
            template.data.clone(),
        )
    };
    assert!(build(&limits[..71]).is_err());
    assert!(build(&[5; 72]).is_err());
    let mut invalid_tail = limits;
    invalid_tail[77] = 5;
    assert!(build(&invalid_tail).is_err());
    let mut game = build(&limits)?;
    assert_eq!(game.base.race_grades.len(), 72);
    assert_eq!(game.base.race_grades, build(&limits[..72])?.base.race_grades);
    game.set_rule_master(23);
    advance(&mut game, 12, Stage::Train)?;
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    advance(&mut game, 20, Stage::Train)?;
    game.set_fan_count(20, 100_000)?;
    assert_eq!(game.base.race_grades[19], 0);
    assert!(!game.list_actions()?.contains(&Action::Race));
    game.set_race_filter(20, 8)?;
    assert_eq!(game.base.race_grades[20], 0);
    game.use_taiwan_training()?;
    game.set_race_filter(20, 1)?;
    assert!(game.optional_races()?.is_empty());
    assert_eq!(game.base.race_grades[20], 4);
    assert_eq!(game.base.race_grades.len(), 72);
    // T23 只有 G1 和公开赛。限制最高到 G2 时，实际只剩公开赛。
    assert_eq!(game.base.race_grades[22], 4);
    game.set_race_aptitudes(Aptitudes {
        ground: [8; 2],
        distance: [8; 4],
        style: [8; 4],
    })?;
    assert!(game.optional_races()?.is_empty());
    assert!(game.enter_race(&Action::Race).is_err());
    advance(&mut game, 21, Stage::Train)?;
    let offered = game.optional_races()?;
    assert!(!offered.is_empty());
    assert!(offered.iter().all(|p| p.tier() == Some(4)));
    game.set_race_entries(21, &[626])?;
    assert!(game.optional_races()?.is_empty());
    Ok(())
}

#[test]
fn inheritance_rebuilds_the_grade_table_and_the_deadline_mask_together() -> Result<()> {
    let mut game = panel(100601, 54)?;
    assert_eq!(game.race_aptitudes()?, ([7, 6], [3, 7, 7, 6]));
    let mut config = crate::IslandConfig::parse("min_race_aptitude=7", None)?;
    game.configure(&config)?;
    // T56 草地长距离的 G1 在继承前被筛掉，当日最高只剩英里 G2。
    let g1_at_56 = |g: &IslandGame| g.base.uma.find_free_race(55).is_some_and(|s| s.mask.contains_turn(55));
    assert_eq!(game.base.race_grades[55], 2);
    assert!(!g1_at_56(&game));
    config.min_race_aptitude = 9;
    let before = game.clone();
    assert!(game.configure(&config).is_err());
    assert_eq!(game, before);
    advance(&mut game, 55, Stage::Begin)?;
    let inheritance = |long| Aptitudes {
        ground: [7, 6],
        distance: [3, 7, 7, long],
        style: [7; 4],
    };
    let before = game.clone();
    assert!(game.set_race_aptitudes(inheritance(9)).is_err());
    assert_eq!(game, before);
    game.set_race_aptitudes(inheritance(7))?;
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(7))?;
    assert_eq!(game.race_aptitudes()?, ([7, 6], [3, 7, 7, 7]));
    assert_eq!(game.base.race_grades[55], 1);
    assert!(g1_at_56(&game));
    assert!(game.next());
    advance(&mut game, 56, Stage::Train)?;
    game.set_fan_count(56, 20_000)?;
    assert!(optional_ids(&game)?.contains(&4));
    Ok(())
}

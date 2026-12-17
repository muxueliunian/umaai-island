use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::replay::game_for_replay;
use crate::game::{ActionOutcome, EventEffects, FixedEvent, KnownEvents, RaceResult};

// 跳过待测区间前的行动，只登记建设和已到期的粉丝数。待测比赛走报名及 End 实结。
fn advance(game: &mut IslandGame, day: u8, stage: Stage) -> Result<()> {
    let mut rng = StdRng::seed_from_u64(34);
    while game.day()? != day || game.stage != stage {
        let current = game.day()?;
        assert!(current <= day);
        if game.stage == Stage::Train {
            if let Some(Deadline::Fans(fans)) = game.deadline(current)? {
                game.set_fan_count(current, fans)?;
            }
            game.record_turn(current, 0, false)?;
        } else {
            game.run_fixture_stage(&RandomTrainer, &mut rng)?;
        }
        assert!(game.next(), "T{current} {:?}", game.stage);
    }
    Ok(())
}

fn panel(uma: u32, day: u8) -> Result<IslandGame> {
    let template = game_for_replay()?;
    let mut game = IslandGame::newgame(
        uma,
        &[300194, 302574],
        template.base.inherit.clone(),
        &template.base.race_grades,
        template.data.clone(),
    )?;
    game.set_rule_master(23);
    advance(&mut game, day, Stage::Train)?;
    Ok(game)
}

fn enter(game: &mut IslandGame, action: Action) -> Result<()> {
    game.ensure_action(&action)?;
    game.enter_race(&action)?;
    assert!(game.next());
    assert_eq!(game.stage, Stage::End);
    Ok(())
}

fn result(program_id: u32, rank: u16, goal: RaceGoal) -> KnownEvents {
    let result = RaceResult {
        program_id,
        rank,
        goal,
        fans: 60_000,
        effects: EventEffects::default(),
        development: 0,
    };
    KnownEvents::End {
        outcome: Some(ActionOutcome::Race { result }),
        events: vec![],
    }
}

fn optional_ids(game: &IslandGame) -> Result<Vec<u32>> {
    Ok(game.optional_races()?.iter().map(|race| race.id).collect())
}

#[test]
fn same_day_targets_have_distinct_entry_and_placement_requirements() -> Result<()> {
    let mut game = panel(113501, 44)?;
    assert_eq!(game.target_branches()?, [168, 76]);
    let before = game.clone();
    assert!(game.list_actions().is_err());
    assert!(game.set_target_branch(44, None).is_err());
    assert!(game.set_target_branch(45, Some(168)).is_err());
    assert!(game.set_target_branch(44, Some(167)).is_err());
    assert!(game.set_target_race_grade(44, 1).is_err());
    assert_eq!(game, before);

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
        let pending = branch.clone();
        assert!(branch.settle_events(44, result(other, 1, RaceGoal::Met)).is_err());
        assert_eq!(branch, pending);
        let missed = result(id, max_rank + 1, RaceGoal::Met);
        assert!(branch.settle_events(44, missed).is_err());
        assert_eq!(branch, pending);
        branch.settle_events(44, result(id, max_rank, RaceGoal::Met))?;
        assert_eq!(branch.last_race().map(|r| (r.program_id, r.rank)), Some((id, max_rank)));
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
    early.settle_events(69, result(1114, 1, RaceGoal::Met))?;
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
fn conditional_race_does_not_replace_the_next_fixed_target() -> Result<()> {
    let mut game = panel(109201, 59)?;
    game.set_fan_count(59, 20_000)?;
    assert_eq!(game.target_branches()?, [73]);
    let mut taken = game.clone();
    assert!(game.list_actions().is_err());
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
fn fan_deadline_can_retry_missing_end_total_and_stops_only_below_threshold() -> Result<()> {
    let mut game = panel(109001, 23)?;
    game.record_turn(23, 0, false)?;
    assert!(game.next());
    let before = game.clone();
    assert!(game.run_fixture_events(23).is_err());
    assert!(game.set_special_goal(23, true).is_err());
    assert!(game.set_end_fan_count(22, 3000).is_err());
    assert_eq!(game, before);
    for (fans, failure) in [(2999, Some(CareerFailure::Fans)), (3000, None)] {
        let mut branch = game.clone();
        branch.set_end_fan_count(23, fans)?;
        branch.run_fixture_events(23)?;
        assert_eq!(branch.view().fans, Some(fans));
        assert_eq!(branch.career_failure(), failure);
        let finished = branch.clone();
        assert!(branch.set_end_fan_count(23, fans).is_err());
        assert_eq!(branch, finished);
        assert_eq!(branch.next(), failure.is_none());
    }
    Ok(())
}

#[test]
fn special_deadline_needs_an_explicit_result_even_with_enough_fans() -> Result<()> {
    let mut game = panel(109301, 42)?;
    game.set_target_branch(42, None)?;
    game.set_fan_count(42, 60_000)?;
    game.record_turn(42, 0, false)?;
    assert!(game.next());
    let before = game.clone();
    assert!(game.run_fixture_events(42).is_err());
    assert_eq!(game, before);
    for (met, failure) in [(true, None), (false, Some(CareerFailure::Special))] {
        let mut branch = game.clone();
        branch.set_special_goal(42, met)?;
        branch.run_fixture_events(42)?;
        assert_eq!(branch.career_failure(), failure);
        assert_eq!(branch.next(), met);
    }
    Ok(())
}

#[test]
fn required_g1_placements_use_actual_grade_rank_and_interval() -> Result<()> {
    // T48 的 G1 胜利早于区间。T57 的 G1 第四和 T58 的 G2 胜利也不计入两次 G1 前三。
    let mut game = panel(100601, 48)?;
    game.set_fan_count(48, 25_000)?;
    enter(&mut game, Action::TargetRace)?;
    game.settle_events(48, result(81, 1, RaceGoal::Met))?;
    assert!(game.next());
    for (day, id, rank) in [(57, 5, 4), (58, 17, 1)] {
        advance(&mut game, day, Stage::Train)?;
        assert_eq!(game.required_grade(day)?, None);
        game.set_race_entries(day, &[id])?;
        enter(&mut game, Action::Race)?;
        game.settle_events(day, result(id, rank, RaceGoal::NotRequired))?;
        assert!(game.next());
    }
    advance(&mut game, 59, Stage::Train)?;
    assert_eq!(game.required_grade(59)?, Some(100));
    game.set_race_entries(59, &[93, 73])?;
    assert_eq!(optional_ids(&game)?, [73]);
    assert_eq!(game.list_actions()?, [Action::Race]);
    enter(&mut game, Action::Race)?;
    let pending = game.clone();
    assert!(game.settle_events(59, result(93, 1, RaceGoal::NotRequired)).is_err());
    assert_eq!(game, pending);
    game.settle_events(59, result(73, 3, RaceGoal::NotRequired))?;
    assert!(game.next());
    advance(&mut game, 60, Stage::Train)?;
    assert_eq!(game.required_grade(60)?, Some(100));
    game.set_race_entries(60, &[74])?;
    enter(&mut game, Action::Race)?;
    for (rank, failure) in [(3, None), (4, Some(CareerFailure::Placements))] {
        let mut branch = game.clone();
        branch.settle_events(60, result(74, rank, RaceGoal::NotRequired))?;
        assert_eq!(branch.race_history().len(), 5);
        assert_eq!(branch.career_failure(), failure);
        assert_eq!(branch.next(), failure.is_none());
    }
    Ok(())
}

#[test]
fn pre_open_wins_count_but_a_g1_runner_up_still_needs_one_win() -> Result<()> {
    let mut game = panel(104601, 20)?;
    game.set_fan_count(20, 350)?;
    game.set_race_entries(20, &[1036])?;
    enter(&mut game, Action::Race)?;
    game.settle_events(20, result(1036, 1, RaceGoal::NotRequired))?;
    assert_eq!(game.last_race().map(|r| r.grade), Some(700));
    assert!(game.next());
    advance(&mut game, 24, Stage::Train)?;
    game.set_race_entries(24, &[625])?;
    enter(&mut game, Action::Race)?;
    for (rank, required) in [(1, None), (2, Some(700))] {
        let mut branch = game.clone();
        branch.settle_events(24, result(625, rank, RaceGoal::NotRequired))?;
        assert!(branch.next());
        advance(&mut branch, 25, Stage::Train)?;
        assert_eq!(branch.required_grade(25)?, required);
        if required.is_some() {
            branch.set_race_entries(25, &[178])?;
            assert_eq!(branch.list_actions()?, [Action::Race]);
            enter(&mut branch, Action::Race)?;
            branch.settle_events(25, result(178, 1, RaceGoal::NotRequired))?;
            assert_eq!(branch.career_failure(), None);
        }
    }
    Ok(())
}

#[test]
fn optional_entry_requires_an_offer_fans_and_the_selected_surface() -> Result<()> {
    let mut game = panel(109001, 20)?;
    let mut missing_fans = game.clone();
    missing_fans.set_race_entries(20, &[633])?;
    let before = missing_fans.clone();
    assert!(missing_fans.enter_race(&Action::Race).is_err());
    assert_eq!(missing_fans, before);

    game.set_fan_count(20, 349)?;
    assert!(optional_ids(&game)?.is_empty());
    game.set_fan_count(20, 350)?;
    assert_eq!(optional_ids(&game)?, [633, 649, 650, 1036]);
    let before = game.clone();
    assert!(game.enter_race(&Action::Race).is_err());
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
    let pending = game.clone();
    for id in [633, 1036] {
        assert!(game.settle_events(20, result(id, 1, RaceGoal::NotRequired)).is_err());
        assert_eq!(game, pending);
    }
    game.settle_events(20, result(649, 1, RaceGoal::NotRequired))?;
    assert_eq!(game.last_race().map(|r| r.grade), Some(400));
    assert!(game.next());
    advance(&mut game, 21, Stage::Train)?;
    assert!(!optional_ids(&game)?.is_empty());
    Ok(())
}

#[test]
fn inheritance_rebuilds_the_grade_table_and_the_deadline_mask_together() -> Result<()> {
    let mut game = panel(100601, 54)?;
    assert_eq!(game.race_aptitudes()?, ([7, 6], [3, 7, 7, 6]));
    game.set_race_filter(54, 7)?;
    // T56 草地长距离的 G1 在继承前被筛掉，当日最高只剩英里 G2。
    let g1_at_56 = |g: &IslandGame| g.base.uma.find_free_race(55).is_some_and(|s| s.mask.contains_turn(55));
    assert_eq!(game.base.race_grades[55], 2);
    assert!(!g1_at_56(&game));
    advance(&mut game, 55, Stage::Begin)?;
    let inheritance = |long| KnownEvents::Begin {
        fixed: Some(FixedEvent::Inheritance {
            effects: EventEffects::default(),
            aptitudes: Some(Aptitudes {
                ground: [7, 6],
                distance: [3, 7, 7, long],
                style: [7; 4],
            }),
        }),
        events: vec![],
    };
    let before = game.clone();
    assert!(game.settle_events(55, inheritance(9)).is_err());
    assert_eq!(game, before);
    game.settle_events(55, inheritance(7))?;
    assert_eq!(game.race_aptitudes()?, ([7, 6], [3, 7, 7, 7]));
    assert_eq!(game.base.race_grades[55], 1);
    assert!(g1_at_56(&game));
    assert!(game.next());
    advance(&mut game, 56, Stage::Train)?;
    game.set_fan_count(56, 20_000)?;
    assert!(optional_ids(&game)?.contains(&4));
    Ok(())
}

use super::*;

const APTITUDES: Aptitudes = Aptitudes {
    ground: [7, 7],
    distance: [7; 4],
    style: [7; 4],
};

fn results(records: &[(u8, u32)]) -> Vec<RaceInput> {
    records
        .iter()
        .map(|&(turn, program_id)| RaceInput {
            turn,
            program_id,
            result_rank: 1,
            fans_gained: None,
        })
        .collect()
}

fn taiwan(uma: u32, day: u8) -> Result<IslandGame> {
    let mut game = panel(uma, day)?;
    game.use_taiwan_training()?;
    game.set_fan_count(day, 100_000)?;
    Ok(game)
}

#[test]
fn historical_program_match_does_not_prove_a_conditional_target_was_forced() -> Result<()> {
    let mut game = taiwan(106201, 1)?;
    game.base.turn = 69;
    game.stage = Stage::End;
    let home = HomeInput {
        route_id: Some(50),
        race_history: results(&[
            (12, 1065),
            (23, 623),
            (31, 163),
            (34, 166),
            (44, 168),
            (52, 25),
            (56, 4),
            (60, 74),
            (70, 79),
        ]),
        ..HomeInput::default()
    };
    game.restore_races(&home, APTITUDES, &mut Vec::new())?;
    assert!(game.program(79)?.eligible_day(70));
    assert_eq!(game.last_race().map(|r| r.goal), Some(RaceGoal::Met));
    assert!(game.confirms_forced_race(12, 1065, None));
    assert!(!game.confirms_forced_race(23, 623, Some(623)));
    assert!(!game.confirms_forced_race(70, 79, None));
    assert!(!game.confirms_forced_race(70, 79, Some(78)));
    assert!(game.confirms_forced_race(70, 79, Some(79)));
    assert!(!game.confirms_forced_race(70, 78, Some(78)));
    Ok(())
}

#[test]
fn target_beats_lit_island_button_and_locks_actual_program() -> Result<()> {
    let mut game = taiwan(108802, 31)?;
    let mut home = HomeInput {
        enabled_commands: vec![3101, 401],
        route_id: Some(88),
        goal_due: Some(GoalInput {
            route_race_id: 1085,
            turn: 31,
            race_type: 0,
            condition_type: 1,
            condition_id: 163,
            condition_value_1: 5,
            program_id: Some(163),
        }),
        available_races: vec![162, 172, 184, 163],
        race_history: results(&[(12, 1096), (22, 635), (29, 169)]),
        ..HomeInput::default()
    };
    let invalid = |input: &HomeInput| game.clone().restore_races(input, APTITUDES, &mut Vec::new()).is_err();
    home.route_id = Some(108802);
    assert!(invalid(&home));
    home.route_id = Some(88);
    home.available_races.pop();
    assert!(invalid(&home));
    home.available_races.push(163);
    home.disabled_commands.push(401);
    assert!(invalid(&home));
    home.disabled_commands.clear();
    let mut warnings = Vec::new();
    game.restore_races(&home, APTITUDES, &mut warnings)?;
    assert!(warnings.is_empty());
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    assert_eq!(game.online_race_program(&Action::TargetRace)?, 163);
    assert!(game.online_race_program(&Action::Race).is_err());
    assert_eq!(game.view().fans, Some(100_000));
    Ok(())
}

#[test]
fn target_branch_must_match_the_server_route_row() -> Result<()> {
    let mut game = taiwan(100901, 34)?;
    let mut home = HomeInput {
        enabled_commands: vec![401],
        route_id: Some(3),
        goal_due: Some(GoalInput {
            route_race_id: 291,
            turn: 34,
            race_type: 0,
            condition_type: 1,
            condition_id: 166,
            condition_value_1: 5,
            program_id: Some(165),
        }),
        available_races: vec![165, 166],
        race_history: results(&[(12, 1067), (29, 185), (31, 162)]),
        ..HomeInput::default()
    };
    assert!(game.clone().restore_races(&home, APTITUDES, &mut Vec::new()).is_err());
    home.goal_due.as_mut().context("缺少目标")?.program_id = Some(166);
    game.restore_races(&home, APTITUDES, &mut Vec::new())?;
    assert_eq!(game.online_race_program(&Action::TargetRace)?, 166);
    assert_eq!(game.target_programs()?, [(166, 5)]);
    Ok(())
}

#[test]
fn optional_race_uses_intersection_and_same_selection_as_settlement() -> Result<()> {
    let mut game = taiwan(100101, 24)?;
    let mut home = HomeInput {
        enabled_commands: vec![101, 401],
        route_id: Some(1),
        available_races: vec![1069, 1107, 652],
        race_history: results(&[(12, 1069)]),
        ..HomeInput::default()
    };
    home.race_history[0].fans_gained = Some(700);
    game.restore_races(&home, APTITUDES, &mut Vec::new())?;
    assert_eq!(game.view().fans, Some(100_000));
    assert_eq!(optional_ids(&game)?, [652, 1107]);
    assert_eq!(game.online_race_program(&Action::Race)?, 1107);
    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    assert_eq!(game.last_race().map(|record| record.program_id), Some(1107));
    Ok(())
}

#[test]
fn restored_g1_progress_uses_actual_ranks_and_only_limits_todays_entries() -> Result<()> {
    let mut home = HomeInput {
        enabled_commands: vec![101, 401],
        route_id: Some(2),
        available_races: vec![73],
        race_history: results(&[(12, 1070), (22, 636), (33, 164), (46, 78), (48, 81), (57, 5), (58, 17)]),
        ..HomeInput::default()
    };
    // T48 的 G1 在区间外，T58 是 G2。T57 若进前三，剩余一场可留到清单外的 T60。
    for rank in [3, 4] {
        home.race_history[5].result_rank = rank;
        let mut game = taiwan(100601, 59)?;
        game.restore_races(&home, APTITUDES, &mut Vec::new())?;
        assert_eq!(game.list_actions()?.contains(&Action::Train(0)), rank == 3);
        assert_eq!(game.online_race_program(&Action::Race)?, 73);
    }
    Ok(())
}

#[test]
fn restored_placement_does_not_carry_into_the_next_deadline() -> Result<()> {
    let mut game = taiwan(107601, 32)?;
    game.set_fan_count(32, 10_000)?;
    let mut home = HomeInput {
        enabled_commands: vec![101, 401],
        route_id: Some(77),
        available_races: vec![173],
        race_history: results(&[(12, 689), (22, 636), (31, 163)]),
        ..HomeInput::default()
    };
    home.race_history[2].result_rank = 3;
    let observed = Aptitudes {
        ground: [7, 3],
        distance: [1, 5, 7, 7],
        ..APTITUDES
    };
    game.restore_races(&home, observed, &mut Vec::new())?;
    assert_eq!(game.list_actions()?, [Action::Train(0), Action::Race]);
    assert_eq!(game.view().fans, Some(10_000));

    // T31 的前三只满足 T32 这一段。T46 草地中距离 G1 需要 25,000 粉丝。
    advance(&mut game, 45, Stage::Train)?;
    assert_eq!(game.list_actions()?, [Action::Race]);
    Ok(())
}

#[test]
fn ura_requires_a_unique_real_entry_in_the_group() -> Result<()> {
    let mut game = taiwan(100101, 74)?;
    let mut home = HomeInput {
        enabled_commands: vec![401],
        route_id: Some(1),
        goal_due: Some(GoalInput {
            route_race_id: 8,
            turn: 74,
            race_type: 1,
            condition_type: 1,
            condition_id: 10001,
            condition_value_1: 1,
            program_id: Some(2019),
        }),
        available_races: vec![2019, 2025],
        race_history: results(&[(12, 1069), (27, 181), (34, 166), (44, 168), (56, 4), (70, 79), (72, 81)]),
        ..HomeInput::default()
    };
    assert!(game.clone().restore_races(&home, APTITUDES, &mut Vec::new()).is_err());
    home.available_races.pop();
    game.restore_races(&home, APTITUDES, &mut Vec::new())?;
    assert_eq!(game.list_actions()?, [Action::FinalRace]);
    assert_eq!(game.online_race_program(&Action::FinalRace)?, 2019);
    assert_eq!(game.prepare_entry(74, &Action::FinalRace)?.program.id, 2019);
    Ok(())
}

#[test]
fn first_plan_keeps_home_and_later_plans_include_today_results() -> Result<()> {
    let mut game = taiwan(100101, 2)?;
    advance(&mut game, 3, Stage::Plan)?;
    let mut home = HomeInput {
        enabled_commands: vec![101, 105],
        disabled_commands: vec![105],
        route_id: Some(1),
        ..HomeInput::default()
    };
    game.restore_races(&home, APTITUDES, &mut Vec::new())?;
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(42))?;
    assert!(game.next());
    assert_eq!(game.list_actions()?, [Action::Train(0)]);
    advance(&mut game, 12, Stage::Train)?;
    home.race_history = results(&[(12, 1069)]);
    assert!(game.clone().restore_races(&home, APTITUDES, &mut Vec::new()).is_err());
    advance(&mut game, 12, Stage::Plan)?;
    home.enabled_commands.clear();
    home.disabled_commands.clear();
    game.restore_races(&home, APTITUDES, &mut Vec::new())?;
    assert_eq!(game.last_race().map(|r| r.day), Some(12));
    assert!(game.next());
    assert_eq!(game.day()?, 13);
    assert!(game.home.is_none());
    Ok(())
}

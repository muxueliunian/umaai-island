use super::*;
use crate::IslandValue;

#[test]
fn fans_and_daily_ceilings_determine_the_last_four_graded_starts() -> Result<()> {
    let mut game = panel(102101, 44)?;
    game.use_taiwan_training()?;
    let progress = |g: &IslandGame| g.race_options()?.progress(44)?.context("缺少 T49 场次目标");
    game.set_fan_count(44, 24_999)?;
    // 同一天即使有多场可报，也只能在 T44、45、47、49 各完成一场。
    let low = progress(&game)?;
    assert_eq!((low.need, low.left), (4, 4));
    assert_eq!(game.list_actions()?, [Action::Race]);
    assert_eq!(game.race_preview(&Action::Race)?.obligation_fraction, 1.0);

    game.set_fan_count(44, 25_000)?;
    assert_eq!(progress(&game)?.left, 6);
    assert_eq!(game.race_schedule(44)?.timing, Schedule::Optional);
    let grades = Arc::make_mut(&mut game.races.original_grades);
    grades[46 - 1] = 2; // 不允许 G1，只剩 OP。
    grades[48 - 1] = 0;
    game.update_race_filter()?;
    assert_eq!(progress(&game)?.left, 4);
    assert_eq!(game.list_actions()?, [Action::Race]);
    Ok(())
}

#[test]
fn an_open_race_does_not_replace_a_graded_start_and_unknown_fans_only_lift_the_fan_limit() -> Result<()> {
    let mut game = panel(102101, 46)?;
    game.use_taiwan_training()?;
    game.set_fan_count(46, 24_999)?;
    assert_eq!(optional_ids(&game)?, [150]);
    assert_eq!(game.race_schedule(46)?.timing, Schedule::Optional);
    assert_eq!(game.race_preview(&Action::Race)?.obligation_fraction, 0.0);
    assert_eq!(game.race_options()?.progress(46)?.context("缺少区间")?.left, 2);

    let mut unknown = game.clone();
    unknown.fans = None;
    assert_eq!(unknown.race_options()?.progress(46)?.context("缺少区间")?.left, 4);
    assert_eq!(unknown.list_actions()?, [Action::Race]);
    assert_eq!(unknown.fan_shortfall()?, 0);
    unknown.set_race_entries(46, &[150])?;
    assert_eq!(unknown.race_schedule(46)?.timing, Schedule::Optional);
    assert_eq!(unknown.race_preview(&Action::Race)?.obligation_fraction, 0.0);
    assert_eq!(unknown.race_options()?.progress(46)?.context("缺少区间")?.left, 3);

    advance(&mut game, 48, Stage::Train)?;
    assert_eq!(game.race_schedule(48)?.timing, Schedule::None);
    assert!(!game.list_actions()?.contains(&Action::Race));
    Ok(())
}

#[test]
fn a_low_fan_start_can_unlock_the_only_g1_without_a_placement_bonus() -> Result<()> {
    let mut game = panel(106201, 22)?;
    game.use_taiwan_training()?;
    game.set_fan_count(22, 808)?;
    let progress = game.race_options()?.progress(22)?.context("缺少 T24 场次目标")?;
    assert_eq!((progress.need, progress.left), (1, 0));
    assert_eq!(game.race_schedule(22)?.timing, Schedule::Optional);
    let preview = game.race_preview(&Action::Race)?;
    assert_eq!(preview.obligation_fraction, 0.0);
    assert!(preview.fans >= game.fan_shortfall()?);
    let value = IslandValue::default();
    let score = value.score_action(&game, &Action::Race)?;
    let mut enough = game.clone();
    enough.set_fan_count(22, 4_500)?;
    assert!((score - value.score_action(&enough, &Action::Race)? - 1_000.0).abs() < 1e-8);

    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    advance(&mut game, 24, Stage::Train)?;
    assert_eq!(game.list_actions()?, [Action::Race]);
    assert_eq!(optional_ids(&game)?, [625]);
    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    assert!(!game.career_failed());
    Ok(())
}

#[test]
fn only_the_selected_qualifying_entry_earns_the_remaining_share() -> Result<()> {
    let mut game = panel(100601, 57)?;
    game.set_fan_count(57, 100_000)?;
    game.set_race_entries(57, &[5])?;
    let value = IslandValue::default();
    let score = |g: &IslandGame| value.score_action(g, &Action::Race);
    // T57、59、60 各能跑一次 G1。只改变区间内的历史，不触发连战或粉丝缺口。
    let mut one = game.clone();
    let mut two = game.clone();
    for (day, id) in [(52, 1), (54, 3)] {
        let entry = two.project_entry(Schedule::Optional, two.program(id)?)?;
        two.record_race(two.race_record(day, entry)?)?;
        if day == 52 {
            one = two.clone();
        }
    }
    assert!(two.race_options()?.progress(57)?.is_none());
    assert_eq!(two.race_preview(&Action::Race)?.obligation_fraction, 0.0);
    assert!((score(&game)? - score(&two)? - 2_000.0 / 3.0).abs() < 1e-8);
    assert!((score(&one)? - score(&two)? - 1_000.0 / 3.0).abs() < 1e-8);

    // 草地 D 时 T59 的 G1 预计第四。T57、60 仍有泥地 G1，今天可选但须优先报达标场。
    one.set_race_filter(57, 4)?;
    one.set_race_aptitudes(Aptitudes {
        ground: [4, 7],
        distance: [7; 4],
        style: [7; 4],
    })?;
    one.set_race_entries(57, &[5, 1108])?;
    assert_eq!(one.race_schedule(57)?.timing, Schedule::Optional);
    assert_eq!(optional_ids(&one)?, [5, 1108]);
    assert_eq!(one.online_race_program(&Action::Race)?, 1108);
    assert_eq!(one.race_preview(&Action::Race)?.obligation_fraction, 0.5);

    // 当日只有 G3，或者 G1 预计第四，即使还有欠场也不能获得加分。
    for g in [&mut game, &mut two] {
        g.set_race_entries(57, &[34])?;
    }
    assert_eq!(score(&game)?, score(&two)?);
    for g in [&mut game, &mut two] {
        g.set_race_entries(57, &[5])?;
        g.set_race_filter(57, 4)?;
        g.set_race_aptitudes(Aptitudes {
            ground: [7; 2],
            distance: [7, 4, 7, 7],
            style: [7; 4],
        })?;
    }
    assert_eq!(score(&game)?, score(&two)?);
    Ok(())
}

#[test]
fn projected_rank_breaks_a_same_grade_tie_before_program_id() -> Result<()> {
    let mut game = panel(100601, 60)?;
    game.set_fan_count(60, 25_000)?;
    game.set_race_filter(60, 4)?;
    game.set_race_aptitudes(Aptitudes {
        ground: [4, 7],
        distance: [7; 4],
        style: [7; 4],
    })?;
    game.set_race_entries(60, &[74, 1022])?;
    assert_eq!(game.list_actions()?, [Action::Race]);
    assert_eq!(optional_ids(&game)?, [1022]);
    assert_eq!(game.online_race_program(&Action::Race)?, 1022);
    assert_eq!(game.race_preview(&Action::Race)?.obligation_fraction, 1.0);
    enter(&mut game, Action::Race)?;
    finish(&mut game)?;
    assert_eq!(game.last_race().map(|r| (r.program_id, r.rank)), Some((1022, 1)));
    Ok(())
}

#[test]
fn ordinary_and_fan_only_routes_have_no_placement_progress() -> Result<()> {
    for id in [100101, 109001, 104101, 108101, 102501, 106801, 106301] {
        let mut game = panel(id, 20)?;
        game.use_taiwan_training()?;
        game.set_fan_count(20, 100_000)?;
        for day in 20..=72 {
            assert!(game.race_options()?.progress(day)?.is_none(), "{id} T{day}");
        }
        if game.list_actions()?.contains(&Action::Race) {
            assert_eq!(game.race_preview(&Action::Race)?.obligation_fraction, 0.0);
        }
    }
    Ok(())
}

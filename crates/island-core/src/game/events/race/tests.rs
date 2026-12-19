//! 报名、赛奖、粉丝与提前终止。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::super::tests::known_turn;
use crate::game::test_game;
use crate::game::{Action, CareerFailure, HomeCommands, IslandGame, Stage};

fn panel(game: &mut IslandGame, day: u8) -> Result<()> {
    let mut rng = StdRng::seed_from_u64(74);
    while (game.day()?, game.stage) != (day, Stage::Train) {
        known_turn(game, &mut rng)?;
        assert!(game.next());
    }
    Ok(())
}

fn finish(game: &mut IslandGame) -> Result<()> {
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(17))
}

#[test]
fn fan_preview_uses_program_fans_aptitudes_and_server_membership() -> Result<()> {
    let mut game = test_game()?;
    assert_eq!(game.deck_fan_bonus(), 55);
    let before = game.clone();
    for (day, id, expected) in [
        (12, 1090, 1139),
        (20, 633, 4719),
        (23, 623, 10578),
        (31, 162, 17088),
        // 日服 3101 短距适性 D，第 4 名实际基数 785。
        (69, 3101, 1277),
        (74, 2001, 11392),
        (76, 2101, 16275),
        (78, 2201, 48825),
    ] {
        assert_eq!(game.race_fans_preview(day, id)?, expected);
    }
    assert!(game.race_fans_preview(0, 633).is_err());
    assert!(game.race_fans_preview(79, 633).is_err());
    assert_eq!(game, before);
    game.use_taiwan_training()?;
    assert!(game.race_fans_preview(69, 3101).is_err());
    assert_eq!(game.race_fans_preview(20, 633)?, 4719);
    Ok(())
}

#[test]
fn debut_is_credited_once_at_end() -> Result<()> {
    let mut game = test_game()?;
    panel(&mut game, 12)?;
    game.set_fan_count(12, 1)?;
    game.apply_root_action(&Action::TargetRace, &mut StdRng::seed_from_u64(1))?;
    assert!(game.next());
    assert!(game.last_race().is_none());
    assert!(!game.uma().win_races.contains_turn(11));
    assert_eq!(game.view().fans, Some(1));
    let points = game.progress()?.view().points;
    finish(&mut game)?;
    assert!(game.uma().win_races.contains_turn(11));
    assert_eq!(game.view().fans, Some(1140));
    let race = game.last_race().context("出道赛")?;
    assert_eq!((race.program_id, race.rank, race.development), (1090, 1, 60));
    assert_eq!(game.progress()?.view().points, points + 60);
    let paid = game.clone();
    finish(&mut game)?;
    assert_eq!(game, paid);
    assert!(game.next());
    panel(&mut game, 13)?;
    assert!(game.optional_races()?.is_empty());
    assert!(game.set_race_entries(13, &[298, 946, 951]).is_err());
    assert!(!game.list_actions()?.contains(&Action::Race));
    Ok(())
}

#[test]
fn third_consecutive_start_costs_extra_vital_and_motivation() -> Result<()> {
    let mut game = test_game()?;
    panel(&mut game, 18)?;
    let mut rng = StdRng::seed_from_u64(918);
    let trainer = crate::IslandTrainer::new(crate::IslandConfig::parse("sample_order = [0]", None)?);
    for day in 18..=20 {
        panel(&mut game, day)?;
        assert!(game.has_enough_fans()?);
        game.set_fan_count(day, 100_000 * u32::from(day))?;
        game.base.uma.vital = 70;
        game.base.uma.motivation = 4;
        game.base.uma.flags.positive_thinking_count = 0;
        game.apply_root_action(&Action::Race, &mut rng)?;
        assert!(game.next());
        game.run_stage(&trainer, &mut rng)?;
        assert_eq!(game.uma().vital, if day == 20 { 40 } else { 55 });
        assert_eq!(game.uma().motivation, if day == 20 { 3 } else { 4 });
        assert!(game.next());
    }
    Ok(())
}

#[test]
fn known_fans_do_not_end_a_non_target_day() -> Result<()> {
    let mut game = test_game()?;
    panel(&mut game, 7)?;
    game.set_fan_count(7, 0)?;
    assert!(game.target_programs()?.is_empty());
    assert!(game.has_enough_fans()?);
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(42))?;
    assert!(!game.career_failed());
    assert!(game.next());
    Ok(())
}

#[test]
fn target_entry_failure_ends_the_career_only_when_ineligible() -> Result<()> {
    let mut game = test_game()?;
    panel(&mut game, 23)?;
    // 夹具略过出道赛，只补足本场的最低参赛粉丝数。
    game.set_fan_count(23, 1000)?;
    assert!(game.record_missed_target(23).is_err());
    assert!(game.race_development_preview(&Action::TargetRace).is_ok());
    game.set_fan_count(23, 999)?;
    assert!(game.list_actions().is_err());
    assert!(game.race_development_preview(&Action::TargetRace).is_err());
    assert_eq!(game.career_failure(), None);
    let mut gate = game.clone();
    gate.set_fan_count(23, 1000)?;
    assert_eq!(gate.list_actions()?, [Action::TargetRace]);
    assert!(gate.record_missed_target(23).is_err());
    gate.set_home_commands(23, HomeCommands::new(&[401], &[401], None))?;
    gate.record_missed_target(23)?;
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(9))?;
    assert_eq!(game.career_failure(), Some(CareerFailure::NotEntered));
    assert!(game.last_race().is_none());
    assert!(game.record_action(23, 0, false).is_err());
    assert!(game.set_fan_count(23, 2_000).is_err());
    assert!(!game.next());
    Ok(())
}

#[test]
fn new_fan_total_reaches_card_30086_on_the_following_panel() -> Result<()> {
    let seed = test_game()?;
    let mut game = IslandGame::newgame(
        102902,
        &[300864, 302574],
        seed.base.inherit.clone(),
        &seed.base.race_grades,
        seed.data.clone(),
    )?;
    game.set_rule_master(19);
    panel(&mut game, 12)?;
    game.set_fan_count(12, 1)?;
    game.apply_root_action(&Action::TargetRace, &mut StdRng::seed_from_u64(2))?;
    let entered = game.clone();
    assert!(game.use_taiwan_training().is_err());
    assert_eq!(game, entered);
    assert!(game.next());
    let mut lower = game.clone();
    let prior = lower.clone();
    assert!(lower.use_taiwan_training().is_err());
    assert_eq!(lower, prior);
    finish(&mut lower)?;
    assert!(lower.next());
    panel(&mut lower, 13)?;
    lower.reset_distribution();
    lower.base.distribution[0] = vec![0];
    game.fans = Some(200_000 - game.race_fans_preview(12, 1090)?);
    finish(&mut game)?;
    assert!(game.next());
    panel(&mut game, 13)?;
    game.reset_distribution();
    game.base.distribution[0] = vec![0];
    assert_eq!(game.view().fans, Some(200_000));
    let boosted = game.training_preview(&Action::Train(0))?;
    assert!(game.set_fan_count(13, 9_999).is_err());
    assert!(game.use_taiwan_training().is_err());
    assert!(boosted.lower[0] > lower.training_preview(&Action::Train(0))?.lower[0]);
    Ok(())
}

#[test]
fn missing_ura_qualifier_blocks_semifinal() -> Result<()> {
    let mut game = test_game()?;
    panel(&mut game, 74)?;
    game.record_action(74, 0, false)?;
    assert!(game.next());
    panel(&mut game, 76)?;
    game.apply_root_action(&Action::FinalRace, &mut StdRng::seed_from_u64(31))?;
    assert!(game.next());
    let before = game.clone();
    let error = finish(&mut game).unwrap_err();
    assert!(error.to_string().contains("前序 T74"));
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn actual_fans_filters_and_home_restrictions_share_the_same_candidates() -> Result<()> {
    let mut game = test_game()?;
    panel(&mut game, 20)?;
    game.set_fan_count(20, 1_447)?;
    game.set_race_filter(20, 1)?;
    game.use_taiwan_training()?;
    assert!(game.optional_races()?.iter().any(|p| p.id == 633));
    game.set_home_commands(20, HomeCommands::new(&[101, 401], &[401], None))?;
    assert!(game.optional_races()?.is_empty());
    assert!(game.race_development_preview(&Action::Race).is_err());
    assert!(!game.list_actions()?.contains(&Action::Race));
    game.record_action(20, 0, false)?;
    assert!(game.next());
    finish(&mut game)?;
    assert_eq!(game.view().fans, Some(1_447));
    Ok(())
}

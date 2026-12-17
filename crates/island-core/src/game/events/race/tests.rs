//! 赛前资格、实录缺失与终止。只走给定动作，不运行完整决策器。

use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use super::super::tests::known_turn;
use crate::game::replay::game_for_replay;
use crate::game::{
    Action, ActionOutcome, CareerFailure, EventEffects, HomeCommands, IslandGame, KnownEvents, RaceGoal, RaceResult,
    Stage,
};

fn panel(game: &mut IslandGame, day: u8) -> Result<()> {
    let mut rng = StdRng::seed_from_u64(74);
    while (game.day()?, game.stage) != (day, Stage::Train) {
        known_turn(game, &mut rng)?;
        assert!(game.next());
    }
    Ok(())
}

fn finish(id: u32, rank: u16, goal: RaceGoal, fans: u32, development: u16) -> KnownEvents {
    KnownEvents::End {
        outcome: Some(ActionOutcome::Race {
            result: RaceResult {
                program_id: id,
                rank,
                fans,
                development,
                goal,
                effects: EventEffects {
                    stats: [0, 0, 0, 0, 0, 7],
                    ..Default::default()
                },
            },
        }),
        events: vec![],
    }
}

#[test]
fn unknown_or_invalid_debut_does_not_mark_a_win_or_change_any_stream() -> Result<()> {
    let mut game = game_for_replay()?;
    panel(&mut game, 12)?;
    game.set_fan_count(12, 1)?;
    game.apply_root_action(&Action::TargetRace, &mut StdRng::seed_from_u64(1))?;
    assert!(game.next());
    let pending = game.clone();
    assert!(game.last_race().is_none());
    assert!(!game.uma().win_races.contains_turn(11));
    assert!(game.view().fans.is_none());
    for input in [
        KnownEvents::End { outcome: None, events: vec![] },
        finish(1090, 0, RaceGoal::Met, 1_151, 60),
        finish(1090, 10, RaceGoal::Met, 1_151, 60),
        finish(623, 1, RaceGoal::Met, 1_151, 60),
        finish(1090, 1, RaceGoal::NotRequired, 1_151, 60),
        finish(1090, 1, RaceGoal::Failed, 1_151, 60),
        finish(1090, 1, RaceGoal::Met, 0, 60),
    ] {
        assert!(game.settle_events(12, input).is_err());
        assert!(!game.next());
        assert_eq!(game, pending);
    }
    let mut won = game.clone();
    won.settle_events(12, finish(1090, 1, RaceGoal::Met, 1_151, 60))?;
    assert!(won.uma().win_races.contains_turn(11));
    assert_eq!(won.view().fans, Some(1_151));
    // 出道要求参赛，亚军满足条件，但不能在胜场掩码内置位。
    game.settle_events(12, finish(1090, 2, RaceGoal::Met, 500, 10))?;
    assert!(!game.uma().win_races.contains_turn(11));
    assert_eq!(game.last_race().context("出道记录")?.rank, 2);
    assert_eq!(game.progress()?.view().points, pending.progress()?.view().points + 10);
    let paid = game.clone();
    assert!(
        game.settle_events(12, finish(1090, 1, RaceGoal::Met, 1_151, 60))
            .is_err()
    );
    assert_eq!(game, paid);
    for (branch, lost) in [(&mut won, false), (&mut game, true)] {
        assert!(branch.next());
        panel(branch, 13)?;
        assert!(branch.optional_races()?.is_empty());
        assert_eq!(branch.set_race_entries(13, &[298, 946, 951]).is_ok(), lost);
        assert_eq!(branch.list_actions()?.contains(&Action::Race), lost);
    }
    Ok(())
}

#[test]
fn final_defeat_is_terminal_and_does_not_issue_ending_rewards() -> Result<()> {
    let mut game = game_for_replay()?;
    panel(&mut game, 78)?;
    let before = game.uma().skill_pt;
    game.apply_root_action(&Action::FinalRace, &mut StdRng::seed_from_u64(7))?;
    assert!(game.next());
    let pending = game.clone();
    for bad in [
        finish(2211, 2, RaceGoal::Met, 300_000, 0),
        finish(2211, 1, RaceGoal::Met, 300_000, 1),
    ] {
        assert!(game.settle_events(78, bad).is_err());
        assert_eq!(game, pending);
    }
    game.settle_events(78, finish(2211, 2, RaceGoal::Failed, 300_000, 0))?;
    assert_eq!(game.uma().skill_pt, before + 7);
    assert_eq!(game.career_failure(), Some(CareerFailure::Target));
    assert_eq!(game.hints().level(21036, 2), 0);
    assert!(!game.next());
    Ok(())
}

#[test]
fn target_entry_failure_requires_evidence_and_explicit_confirmation() -> Result<()> {
    let mut game = game_for_replay()?;
    panel(&mut game, 23)?;
    assert!(game.record_missed_target(23).is_err());
    assert!(game.race_development_preview(&Action::TargetRace).is_err());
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
    game.record_missed_target(23)?;
    assert_eq!(game.career_failure(), Some(CareerFailure::NotEntered));
    assert!(game.last_race().is_none());
    assert!(game.record_turn(23, 0, false).is_err());
    assert!(game.set_fan_count(23, 2_000).is_err());
    assert!(!game.next());
    Ok(())
}

#[test]
fn new_fan_total_reaches_card_30086_on_the_following_panel() -> Result<()> {
    let seed = game_for_replay()?;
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
    lower.settle_events(12, finish(1090, 1, RaceGoal::Met, 9_999, 60))?;
    assert!(lower.next());
    panel(&mut lower, 13)?;
    lower.reset_distribution();
    lower.base.distribution[0] = vec![0];
    game.settle_events(12, finish(1090, 1, RaceGoal::Met, 200_000, 60))?;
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
fn missing_json_reward_fans_or_rank_never_means_victory() -> Result<()> {
    let valid = serde_json::to_value(finish(1090, 2, RaceGoal::Met, 500, 10))?;
    assert!(serde_json::from_value::<KnownEvents>(valid.clone()).is_ok());
    for key in ["rank", "program_id", "goal", "fans", "effects", "development"] {
        let mut input = valid.clone();
        input["outcome"]["result"].as_object_mut().context("赛果")?.remove(key);
        assert!(serde_json::from_value::<KnownEvents>(input).is_err(), "{key}");
    }
    Ok(())
}

#[test]
fn construction_only_replay_cannot_supply_a_missing_ura_win() -> Result<()> {
    let mut game = game_for_replay()?;
    panel(&mut game, 74)?;
    game.record_turn(74, 0, false)?;
    assert!(game.next());
    panel(&mut game, 76)?;
    game.apply_root_action(&Action::FinalRace, &mut StdRng::seed_from_u64(31))?;
    assert!(game.next());
    let before = game.clone();
    let error = game.run_fixture_events(76).unwrap_err();
    assert!(error.to_string().contains("前序 T74"));
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn actual_fans_filters_and_home_restrictions_share_the_same_candidates() -> Result<()> {
    let mut game = game_for_replay()?;
    panel(&mut game, 20)?;
    game.set_fan_count(20, 1_447)?;
    game.set_race_filter(20, 1)?;
    game.use_taiwan_training()?;
    assert!(game.optional_races()?.iter().any(|p| p.id == 633));
    game.set_home_commands(20, HomeCommands::new(&[101, 401], &[401], None))?;
    assert!(game.optional_races()?.is_empty());
    assert!(game.race_development_preview(&Action::Race).is_err());
    assert!(!game.list_actions()?.contains(&Action::Race));
    game.record_turn(20, 0, false)?;
    assert!(game.next());
    assert!(game.set_end_fan_count(20, 1_446).is_err());
    game.set_end_fan_count(20, 1_448)?;
    game.run_fixture_events(20)?;
    assert_eq!(game.view().fans, Some(1_448));
    Ok(())
}

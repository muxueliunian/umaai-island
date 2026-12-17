//! 跨回合固有按行动前状态和成功实结分别核对。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::{Game, PersonType, SupportCard};
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::replay::game_for_replay;

fn start(deck: &[u32]) -> Result<IslandGame> {
    let fixture = game_for_replay()?;
    let mut game = IslandGame::newgame(
        102902,
        deck,
        fixture.base.inherit.clone(),
        &fixture.base.race_grades,
        fixture.data.clone(),
    )?;
    game.set_rule_master(30108);
    Ok(game)
}

fn first_panel(deck: &[u32]) -> Result<IslandGame> {
    let mut game = start(deck)?;
    game.run_fixture_stage(&RandomTrainer, &mut StdRng::seed_from_u64(1))?;
    assert!(game.next());
    game.reset_distribution();
    game.base.uma.vital = 15;
    Ok(game)
}

#[test]
fn starting_bond_reaches_each_support_once_and_not_staff() -> Result<()> {
    let deck = [301464, 302574, 301884, 300194];
    let mut game = start(&deck)?;
    for (i, id) in deck.into_iter().enumerate() {
        let expected = SupportCard::new(id)?.friendship + 5;
        assert_eq!(game.persons[i].friendship, expected);
        assert_eq!(game.base.deck[i].friendship, expected);
    }
    assert_eq!(game.persons[0].friendship, 20);
    assert_eq!(game.persons[1].person_type, PersonType::ScenarioCard);
    assert_eq!(game.persons[2].person_type, PersonType::OtherFriend);
    assert!(game.person_is_available(2));
    assert!(!game.person_is_available(1));
    assert_eq!(game.persons[4].friendship, 0);
    assert_eq!(game.persons[5].friendship, 0);
    game.use_taiwan_training()?;
    game.run_fixture_stage(&RandomTrainer, &mut StdRng::seed_from_u64(2))?;
    assert_eq!(game.persons[0].friendship, 20);
    let no_bonus = start(&[302574, 300194])?;
    assert_eq!(no_bonus.persons[0].friendship, SupportCard::new(302574)?.friendship);
    Ok(())
}

#[test]
fn failure_card_requires_a_consistent_observed_rate_for_this_turn() -> Result<()> {
    let mut game = first_panel(&[301084, 302574])?;
    game.base.distribution[0] = vec![0];
    let train = Action::Train(0);
    let saved = game.clone();
    assert!(game.training_preview(&train).unwrap_err().to_string().contains("30108"));
    assert!(game.set_observed_failure_rate(2, 0, 0).is_err());
    assert!(game.set_observed_failure_rate(1, 4, 0).is_err());
    assert!(game.set_observed_failure_rate(1, 0, 101).is_err());
    assert!(game.set_observed_failure_rate(1, 0, 1).is_err());
    assert_eq!(game, saved);
    game.set_observed_failure_rate(1, 0, 0)?;
    game.set_observed_failure_rate(1, 0, 0)?;
    let ready = game.clone();
    assert!(game.set_observed_failure_rate(1, 0, 1).is_err());
    assert!(
        game.settle_training(&train, false, &mut StdRng::seed_from_u64(1))
            .is_err()
    );
    assert_eq!(game.training_preview(&train)?.failure_rate, 0);
    assert_eq!(game.fork_for_rollout(7).training_preview(&train)?.failure_rate, 0);
    assert_eq!(game, ready);
    game.apply_root_action(&train, &mut StdRng::seed_from_u64(3))?;
    assert_eq!(game.train_level_count[0], 1);
    assert!(game.next());
    game.run_fixture_stage(&RandomTrainer, &mut StdRng::seed_from_u64(4))?;
    assert!(game.next());
    assert_eq!(game.day()?, 2);
    assert_eq!(game.support_history, SupportHistory::default());
    Ok(())
}

#[test]
fn observed_certain_failure_rejects_a_success_without_mutation() -> Result<()> {
    let mut game = first_panel(&[301084, 302574])?;
    game.base.distribution[0] = vec![0];
    game.base.uma.vital = 0;
    game.base.uma.flags.bad_trainer = true;
    game.set_observed_failure_rate(1, 0, 100)?;
    let train = Action::Train(0);
    assert_eq!(game.training_preview(&train)?.failure_rate, 100);
    let before = game.clone();
    assert!(
        game.settle_training(&train, true, &mut StdRng::seed_from_u64(1))
            .is_err()
    );
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn fan_card_requires_fans_and_respects_the_cap() -> Result<()> {
    let mut game = first_panel(&[300864, 302574])?;
    game.base.distribution[0] = vec![0];
    let train = Action::Train(0);
    assert!(game.training_preview(&train).is_err());
    assert!(game.set_fan_count(2, 100).is_err());
    assert_eq!(game.view().fans, None);
    game.set_fan_count(1, 0)?;
    let initial = game.training_preview(&train)?;
    game.set_fan_count(1, 9_999)?;
    assert_eq!(initial, game.training_preview(&train)?);
    game.set_fan_count(1, 200_000)?;
    let high = game.training_preview(&train)?;
    assert!(high.lower[0] > initial.lower[0]);
    game.set_fan_count(1, 999_999)?;
    assert_eq!(game.view().fans, Some(999_999));
    assert_eq!(high, game.training_preview(&train)?);
    game.settle_training(&train, true, &mut StdRng::seed_from_u64(8))?;
    assert!(game.set_fan_count(1, 0).is_err());
    Ok(())
}

#[test]
fn friendship_stack_is_per_card_and_changes_only_after_success() -> Result<()> {
    let mut game = first_panel(&[300914, 301124, 302574])?;
    game.base.distribution[4] = vec![0];
    game.base.distribution[3] = vec![1];
    for slot in 0..2 {
        game.base.deck[slot].friendship = 80;
        game.persons[slot].friendship = 80;
    }
    let mut rng = StdRng::seed_from_u64(106);
    let before = game.clone();
    let action = Action::Train(4);
    assert_eq!(game.training_preview(&action)?, game.training_preview(&action)?);
    let mut failed = game.clone();
    assert!(failed.settle_training(&action, false, &mut rng).is_err());
    assert_eq!(failed, before);
    let mut shared = game.clone();
    shared.base.distribution[3] = vec![0, 1];
    shared.base.distribution[4].clear();
    let snapshot = shared.clone();
    assert!(shared.settle_training(&Action::Train(3), true, &mut rng).is_err());
    assert_eq!(shared, snapshot);
    let mut branch = game.fork_for_rollout(14);
    branch.settle_training(&action, true, &mut rng)?;
    assert_eq!(branch.support_history.friend_counts, [1, 0, 0, 0, 0, 0]);
    assert!(branch.settle_training(&action, true, &mut rng).is_err());
    assert_eq!(branch.support_history.friend_counts[0], 1);
    assert_eq!(game, before);
    for count in [4, 5] {
        let mut capped = game.clone();
        capped.support_history.friend_counts[1] = count;
        capped.settle_training(&Action::Train(3), true, &mut rng)?;
        assert_eq!(capped.support_history.friend_counts[1], 5);
    }
    Ok(())
}

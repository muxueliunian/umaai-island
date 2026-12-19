//! 跨回合固有按行动前状态和成功实结分别核对。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::{Game, PersonType, SupportCard};
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::test_game;

fn start(deck: &[u32]) -> Result<IslandGame> {
    let fixture = test_game()?;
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
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(1))?;
    assert!(game.next());
    game.reset_distribution();
    game.base.uma.vital = 15;
    Ok(game)
}

#[test]
fn levels_are_checked_atomically_and_survive_regional_changes() -> Result<()> {
    let mut game = test_game()?;
    let original = game.clone();
    for invalid in [[1, 1, 1, 1, 1, 0], [1, 1, 1, 1, 31, 1], [51, 1, 1, 1, 1, 1]] {
        assert!(game.set_card_levels(invalid).is_err());
        assert_eq!(game, original);
    }
    game.set_card_levels([50, 50, 50, 50, 30, 50])?;
    assert_eq!(game, original);
    game.set_card_levels([1; 6])?;
    assert_eq!(game.deck_fan_bonus(), 0);
    assert_eq!(game.race_fans_preview(12, 1090)?, 735);
    assert_eq!(game.uma().race_bonus, 5);
    assert!(game.card_unlocked(3));
    game.use_taiwan_training()?;
    assert_eq!(game.uma().race_bonus, 0);
    assert!(!game.card_unlocked(3));
    assert!(game.card_effects.iter().all(|effect| effect.level == 1));
    let mut alternate = original.clone();
    alternate.use_taiwan_training()?;
    alternate.set_card_levels([1; 6])?;
    assert_eq!(game, alternate);
    game.set_card_levels([50, 50, 50, 50, 30, 50])?;
    assert_eq!(game.deck_fan_bonus(), 55);
    assert_eq!(game.uma().race_bonus, original.uma().race_bonus);
    assert_eq!(game.view().construction, original.view().construction);
    for deck in [&[][..], &[300194, 302574]] {
        let mut short = start(deck)?;
        let before = short.clone();
        assert!(short.set_card_levels([1; 6]).is_err());
        assert_eq!(short, before);
    }
    Ok(())
}

#[test]
fn locked_bonds_and_friendship_stacks_follow_each_slot() -> Result<()> {
    let mut game = start(&[301464, 300914, 301124, 300194, 300440, 302574])?;
    game.use_taiwan_training()?;
    let before = game.clone();
    game.set_card_levels([29, 29, 30, 50, 30, 50])?;
    for slot in 0..6 {
        assert_eq!(game.persons[slot].friendship, before.persons[slot].friendship - 5);
    }
    let mut restored = game.clone();
    restored.set_card_levels([50, 50, 50, 50, 30, 50])?;
    assert_eq!(restored, before);
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(1))?;
    assert!(game.next());
    game.reset_distribution();
    for (slot, train) in [(1, 4), (2, 3)] {
        game.base.deck[slot].friendship = 80;
        game.persons[slot].friendship = 80;
        game.base.distribution[train] = vec![slot as i32];
        let group = game.participants(&Action::Train(train as u8))?;
        let counts = game.after_friend_training(&group, false, true)?;
        assert_eq!(counts[slot], u8::from(slot == 2));
    }
    Ok(())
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
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(2))?;
    assert_eq!(game.persons[0].friendship, 20);
    let no_bonus = start(&[302574, 300194])?;
    assert_eq!(no_bonus.persons[0].friendship, SupportCard::new(302574)?.friendship);
    Ok(())
}

#[test]
fn failure_card_uses_the_calculated_rate_in_rollouts() -> Result<()> {
    let mut game = first_panel(&[301084, 302574])?;
    game.base.distribution[0] = vec![0];
    let train = Action::Train(0);
    let saved = game.clone();
    let rate = game.training_preview(&train)?.failure_rate;
    assert!(rate > 0 && rate < 100);
    assert_eq!(game.fork_for_rollout(7).training_preview(&train)?.failure_rate, rate);
    assert_eq!(game, saved);
    game.base.uma.vital = 100;
    assert_eq!(game.training_preview(&train)?.failure_rate, 0);
    game.apply_root_action(&train, &mut StdRng::seed_from_u64(3))?;
    assert_eq!(game.train_level_count[0], 1);
    assert!(game.next());
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(4))?;
    assert!(game.next());
    assert_eq!(game.day()?, 2);
    assert_eq!(game.support_history, SupportHistory::default());
    Ok(())
}

#[test]
fn certain_failure_never_grants_success_rewards() -> Result<()> {
    let mut game = first_panel(&[301084, 302574])?;
    game.base.distribution[0] = vec![0];
    game.base.uma.vital = 0;
    game.base.uma.flags.bad_trainer = true;
    let train = Action::Train(0);
    assert_eq!(game.training_preview(&train)?.failure_rate, 100);
    let before = game.clone();
    game.roll_training(&train, &mut StdRng::seed_from_u64(1))?;
    assert_eq!(game.base.uma.five_status, before.base.uma.five_status);
    assert_eq!(game.base.uma.skill_pt, before.base.uma.skill_pt);
    assert_eq!(game.persons, before.persons);
    assert_eq!(game.train_level_count, before.train_level_count);
    Ok(())
}

#[test]
fn fan_card_defaults_to_zero_and_respects_the_cap() -> Result<()> {
    let mut game = first_panel(&[300864, 302574])?;
    game.base.distribution[0] = vec![0];
    let train = Action::Train(0);
    assert!(game.set_fan_count(2, 100).is_err());
    game.fans = None;
    let initial = game.training_preview(&train)?;
    for fans in [0, 9_999] {
        game.set_fan_count(1, fans)?;
        assert_eq!(initial, game.training_preview(&train)?);
    }
    game.set_fan_count(1, 200_000)?;
    let high = game.training_preview(&train)?;
    assert!(high.lower[0] > initial.lower[0]);
    game.set_fan_count(1, 999_999)?;
    assert_eq!(game.view().fans, Some(999_999));
    assert_eq!(high, game.training_preview(&train)?);
    game.settle_training(&train, true, &mut StdRng::seed_from_u64(8))?;
    assert!(game.set_fan_count(1, 0).is_err());
    assert_eq!(game.fans, Some(999_999));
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
    failed.settle_training(&action, false, &mut rng)?;
    assert_eq!(failed.support_history, before.support_history);
    assert_eq!(failed.persons, before.persons);
    let mut shared = game.clone();
    shared.base.distribution[3] = vec![0, 1];
    shared.base.distribution[4].clear();
    shared.settle_training(&Action::Train(3), true, &mut rng)?;
    assert_eq!(shared.support_history.friend_counts, [0, 1, 0, 0, 0, 0]);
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

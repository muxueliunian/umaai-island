//! 穷举塔克的两次百分骰，单独核对观测的适用时点与结算事务。

use super::TuckerRepeat::{Capped, Miss, Raised, Steady};
use super::*;
use crate::config::EventRules;
use crate::game::replay::game_for_replay;

#[test]
fn default_repeat_raises_motivation_in_four_hundred_of_ten_thousand_pairs() {
    let rules = EventRules::default();
    let mut raised = 0;
    for first in 0..100 {
        for second in 0..100 {
            let mut rolls = [first, second].into_iter();
            let outcome = draw_repeat(rules.repeat, rules.great, || rolls.next().expect("多抽了百分骰"));
            let expected = match (first, second) {
                (40.., _) => Miss,
                (_, 10..) => Steady,
                _ => Raised,
            };
            assert_eq!(outcome, expected, "重复骰 {first}，干劲骰 {second}");
            assert_eq!(rolls.len(), usize::from(expected == Miss));
            raised += usize::from(outcome == Raised);
        }
    }
    assert_eq!(raised, 400);
}

// 保留在 Train，便于在同训已登记、End 尚未开始时检查观测时点。
fn after_training(state: FriendOutState, partner: usize) -> Result<IslandGame> {
    let mut game = game_for_replay()?;
    game.friend.out_state = state;
    game.run_fixture_events(1)?;
    assert!(game.next());
    game.record_turn(1, 0, false)?;
    game.queue_tucker_training([partner].into_iter())?;
    Ok(game)
}

#[test]
fn configured_extremes_are_reported_as_simulated_checks() -> Result<()> {
    let mut root = after_training(FriendOutState::AfterUnlock, 5)?;
    assert!(root.next());
    for (repeat, great, expected) in [(0, 100, Miss), (100, 0, Steady), (100, 100, Raised)] {
        let mut game = root.clone();
        game.uma_mut().motivation = 4;
        game.rules.repeat = repeat;
        game.rules.great = great;
        game.run_fixture_events(1)?;
        let check = game.tucker_report().repeat.context("缺少重复判定")?;
        assert_eq!((check.observed, check.outcome), (false, expected));
    }
    Ok(())
}

#[test]
fn unlock_observation_is_bound_to_one_eligible_begin() -> Result<()> {
    let mut game = game_for_replay()?;
    for state in [FriendOutState::UnClicked, FriendOutState::AfterUnlock] {
        game.friend.out_state = state;
        let before = game.clone();
        assert!(game.set_observed_tucker_unlock(1, true).is_err());
        assert_eq!(game, before);
    }
    game.friend.out_state = FriendOutState::BeforeUnlock;
    game.rules.unlock_low = 100;
    game.rules.unlock_high = 100;
    let before = game.clone();
    assert!(game.set_observed_tucker_unlock(2, false).is_err());
    assert_eq!(game, before);
    game.set_observed_tucker_unlock(1, false)?;
    let pending = game.clone();
    assert!(game.tucker_report().unlock.is_none());
    game.set_observed_tucker_unlock(1, false)?;
    assert_eq!(game, pending);
    assert!(game.set_observed_tucker_unlock(1, true).is_err());
    assert_eq!(game, pending);

    game.run_fixture_events(1)?;
    let check = game.tucker_report().unlock.context("缺少解锁观测")?;
    assert!(check.observed && !check.outcome);
    assert_eq!(game.friend.out_state, FriendOutState::BeforeUnlock);
    let settled = game.clone();
    assert!(game.set_observed_tucker_unlock(1, true).is_err());
    game.run_event_stage(1)?;
    assert_eq!(game, settled);
    assert!(game.next());
    let train = game.clone();
    assert!(game.set_observed_tucker_unlock(1, true).is_err());
    assert_eq!(game, train);

    game.record_turn(1, 0, false)?;
    assert!(game.next());
    game.run_fixture_events(1)?;
    assert!(game.next());
    assert!(game.tucker_report().unlock.is_none());
    game.run_fixture_events(2)?;
    let check = game.tucker_report().unlock.context("缺少次回合解锁判定")?;
    assert_eq!(check.day, 2);
    assert!(!check.observed && check.outcome);
    assert_eq!(game.friend.out_state, FriendOutState::AfterUnlock);
    Ok(())
}

#[test]
fn no_repeat_check_for_first_meeting_or_training_without_tucker() -> Result<()> {
    for (state, partner) in [(FriendOutState::UnClicked, 5), (FriendOutState::AfterUnlock, 0)] {
        let mut game = after_training(state, partner)?;
        assert!(game.next());
        let before = game.clone();
        assert!(game.set_observed_tucker_repeat(1, Miss).is_err());
        assert_eq!(game, before);
        game.run_fixture_events(1)?;
        assert!(game.tucker_report().repeat.is_none());
    }
    Ok(())
}

#[test]
fn repeat_observation_requires_the_unsettled_end_and_cannot_be_replaced() -> Result<()> {
    let mut game = after_training(FriendOutState::AfterUnlock, 5)?;
    game.uma_mut().motivation = 3;
    let train = game.clone();
    assert!(game.set_observed_tucker_repeat(1, Raised).is_err());
    assert_eq!(game, train);
    assert!(game.next());
    let before = game.clone();
    assert!(game.set_observed_tucker_repeat(2, Raised).is_err());
    assert_eq!(game, before);

    game.set_observed_tucker_repeat(1, Raised)?;
    let pending = game.clone();
    assert!(game.tucker_report().repeat.is_none());
    game.set_observed_tucker_repeat(1, Raised)?;
    assert_eq!(game, pending);
    assert!(game.set_observed_tucker_repeat(1, Steady).is_err());
    assert_eq!(game, pending);
    // 登记后若干劲改成满档，入账时也要拒绝矛盾记录。
    game.uma_mut().motivation = 5;
    let capped = game.clone();
    assert!(game.run_fixture_events(1).is_err());
    assert_eq!(game, capped);
    game.uma_mut().motivation = 3;
    game.run_fixture_events(1)?;
    assert_eq!(game.uma().motivation, 4);
    let settled = game.clone();
    assert!(game.set_observed_tucker_repeat(1, Miss).is_err());
    game.run_event_stage(1)?;
    assert_eq!(game, settled);
    assert!(game.next());
    assert!(game.tucker_report().repeat.is_none());
    Ok(())
}

#[test]
fn only_a_capped_hit_is_observable_at_maximum_motivation() -> Result<()> {
    let mut root = after_training(FriendOutState::AfterUnlock, 5)?;
    assert!(root.next());
    for (mood, outcome, expected) in [
        (0, Miss, None),
        (6, Raised, None),
        (4, Miss, Some(4)),
        (4, Steady, Some(4)),
        (4, Raised, Some(5)),
        (4, Capped, None),
        (5, Miss, Some(5)),
        (5, Steady, None),
        (5, Raised, None),
        (5, Capped, Some(5)),
    ] {
        let mut game = root.clone();
        game.uma_mut().motivation = mood;
        game.rules.repeat = if outcome == Miss { 100 } else { 0 };
        let before = game.clone();
        let result = game.set_observed_tucker_repeat(1, outcome);
        let Some(after) = expected else {
            assert!(result.is_err(), "干劲 {mood}，观测 {outcome:?}");
            assert_eq!(game, before);
            continue;
        };
        result?;
        game.run_fixture_events(1)?;
        let check = game.tucker_report().repeat.context("缺少重复观测")?;
        assert_eq!(
            (check.day, check.bond, check.motivation),
            (1, before.persons[5].friendship, mood)
        );
        assert_eq!((check.observed, check.outcome), (true, outcome));
        assert_eq!(game.uma().motivation, after);
        let gain = game.uma().five_status[1] - before.uma().five_status[1];
        assert_eq!(gain, if outcome == Miss { 0 } else { 6 });
    }
    Ok(())
}

#[test]
fn invalid_bond_rejects_unlock_before_resolving_the_observation() -> Result<()> {
    for bond in [-1, 101] {
        let mut game = game_for_replay()?;
        game.friend.out_state = FriendOutState::BeforeUnlock;
        game.persons[5].friendship = bond;
        game.set_observed_tucker_unlock(1, true)?;
        let before = game.clone();
        assert!(game.run_fixture_events(1).unwrap_err().to_string().contains("牵绊越界"));
        assert_eq!(game, before);
    }
    Ok(())
}

#[test]
fn failed_rewards_keep_the_observation_for_retry() -> Result<()> {
    let mut begin = game_for_replay()?;
    begin.friend.out_state = FriendOutState::BeforeUnlock;
    begin.rules.unlock_low = 0;
    begin.rules.unlock_high = 0;
    begin.run_fixture_events(1)?;
    assert!(begin.next());
    begin.record_turn(1, 0, false)?;
    assert!(begin.next());
    begin.run_fixture_events(1)?;
    assert!(begin.next());
    begin.set_observed_tucker_unlock(2, true)?;
    let mut end = after_training(FriendOutState::AfterUnlock, 5)?;
    assert!(end.next());
    end.uma_mut().motivation = 4;
    end.rules.repeat = 0;
    end.set_observed_tucker_repeat(1, Raised)?;

    for (day, mut game) in [(2, begin), (1, end)] {
        let mut expected = game.clone();
        expected.run_fixture_events(day)?;
        // 读取观测后，在实际入账时失败。修复属性后直接重试，不重新输入观测。
        let stamina = game.uma().five_status[1];
        game.uma_mut().five_status[1] = -1;
        let pending = game.clone();
        assert!(game.run_fixture_events(day).is_err());
        assert_eq!(game, pending);
        game.uma_mut().five_status[1] = stamina;
        game.run_fixture_events(day)?;
        assert_eq!(game, expected);
    }
    Ok(())
}

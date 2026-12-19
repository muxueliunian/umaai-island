//! 逐项核对通用事件、训练员选项与随机流。

use anyhow::bail;
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::gamedata::{ActionValue, EventChoice};
use umaai_core::{Ill, UmaFlags};
use umasim::game::{FriendOutState, Trainer};

use super::*;
use crate::game::{Action, test_game};

struct LastChoice;

impl Trainer<IslandGame> for LastChoice {
    fn select_action(&self, _: &IslandGame, _: &[Action], _: &mut StdRng) -> Result<usize> {
        bail!("只测试事件阶段")
    }

    fn select_choice(&self, _: &IslandGame, _: &[Vec<EventChoice>], _: &mut StdRng) -> Result<usize> {
        bail!("事件须携带完整元数据")
    }

    fn select_event_choice(
        &self,
        _: &IslandGame,
        event: &EventData,
        choices: &[Vec<EventChoice>],
        _: &mut StdRng,
    ) -> Result<usize> {
        assert!(matches!(event.id, 4009 | 4010));
        Ok(choices.len() - 1)
    }
}

#[test]
fn new_year_uses_event_choice_and_only_runs_once() -> Result<()> {
    for (turn, pt) in [(24, 20), (48, 35)] {
        let mut game = test_game()?;
        game.base.turn = turn;
        let before = game.uma().skill_pt;
        let mut decision = StdRng::seed_from_u64(1);
        game.run_stage(&LastChoice, &mut decision)?;
        assert_eq!(game.uma().skill_pt, before + pt);
        let paid = game.clone();
        game.run_stage(&LastChoice, &mut decision)?;
        assert_eq!(game, paid);
    }
    Ok(())
}

#[test]
fn inheritance_applies_engine_stats_and_limits_with_one_stream() -> Result<()> {
    for (turn, id) in [(30, 4012), (54, 4013)] {
        let mut game = test_game()?;
        game.base.turn = turn;
        let mut rng = StdRng::seed_from_u64(42);
        let mut expected_rng = rng.clone();
        let mut expected = game.uma().clone();
        let gain = game.base.inherit.inherit(&mut expected_rng);
        expected.add_value(&ActionValue {
            status_pt: gain,
            ..Default::default()
        });
        expected
            .five_status_limit
            .add_eq(&game.base.inherit.inherit_limit(&mut expected_rng));
        let events = game.generate_events(&mut rng);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, id);
        game.apply_event(&events[0], 0, &mut rng)?;
        assert_eq!(game.uma(), &expected);
        assert_eq!(rng, expected_rng);
    }
    Ok(())
}

#[test]
fn inheritance_and_extra_training_drop_odd_remainders_each_time() -> Result<()> {
    for turn in [30, 54] {
        let mut game = test_game()?;
        game.base.turn = turn;
        game.base.uma.five_status = [1199; 5];
        game.base.inherit.blue_count.fill(1);
        game.base.inherit.extra_count.fill(0);
        let mut rng = StdRng::seed_from_u64(82);
        let event = game.generate_events(&mut rng).pop().context("缺少继承事件")?;
        game.apply_event(&event, 0, &mut rng)?;
        assert_eq!(game.uma().five_status, [1204; 5]);
        let mut extra = Data::get()?.system_event("extra_train")?.clone();
        extra.choices[0][0].value.status_pt[0] = 5;
        for expected in [1208, 1212] {
            game.apply_event(&extra, 0, &mut rng)?;
            assert_eq!(game.uma().five_status[0], expected);
        }
    }
    Ok(())
}

#[test]
fn fixed_and_random_event_rewards_round_separately_without_extra_draws() -> Result<()> {
    let mut game = test_game()?;
    game.base.uma.five_status = [1200; 5];
    game.base.uma.five_status_limit = [1207; 5];
    let event = EventData {
        id: 47,
        choices: vec![vec![EventChoice {
            value: ActionValue {
                status_pt: [3, 3, 3, 3, 3, 13],
                ..Default::default()
            },
            extra_status: Some(ExtraStatus::Random { count: 2, value: 5 }),
            ..Default::default()
        }]],
        ..Default::default()
    };
    let mut rng = StdRng::seed_from_u64(37);
    let mut reference = rng.clone();
    let mut expected = [1202; 5];
    for axis in rand::seq::index::sample(&mut reference, 5, 2).iter() {
        expected[axis] = 1206;
    }
    let pt = game.uma().skill_pt;
    game.apply_event(&event, 0, &mut rng)?;
    assert_eq!(game.uma().five_status, expected);
    assert_eq!(game.uma().five_status_limit, [1207; 5]);
    assert_eq!(game.uma().skill_pt, pt + 13);
    assert_eq!(rng, reference);
    Ok(())
}

#[test]
fn suppression_does_not_draw_even_with_guaranteed_unlock() -> Result<()> {
    let mut game = test_game()?;
    game.friend.out_state = FriendOutState::BeforeUnlock;
    game.rules.unlock_low = 100;
    game.rules.unlock_high = 100;
    let mut rng = StdRng::seed_from_u64(0);
    let before = rng.clone();
    for turn in [34, 36, 37, 38, 39, 50, 58, 60, 61, 62, 63, 71, 72, 73, 74, 75, 76, 77] {
        game.base.turn = turn;
        assert!(game.generate_events(&mut rng).is_empty());
        assert_eq!(rng, before);
    }
    Ok(())
}

#[test]
fn support_events_target_card_slots_and_update_chain_counts() -> Result<()> {
    let mut game = test_game()?;
    game.base.turn = 17;
    let mut rng = StdRng::seed_from_u64(178);
    let mut kinds = [false; 3];
    for _ in 0..512 {
        for event in game.generate_events(&mut rng) {
            match event.id {
                8001..=8003 => {
                    kinds[0] = true;
                    let slot = event.person_index.context("缺少事件卡槽")? as usize;
                    assert!(slot < 5);
                    let before = game.persons[slot].friendship;
                    game.apply_event(&event, 0, &mut rng)?;
                    assert_eq!(game.base.deck[slot].friendship, game.persons[slot].friendship);
                    assert!(game.persons[slot].friendship >= before);
                    let [a, b, c] = [8001, 8002, 8003].map(|id| game.base.events.get(&id).copied().unwrap_or(0));
                    assert!(a <= 5 && b <= a && c <= b);
                }
                4002 => kinds[2] = true,
                _ => kinds[1] = true,
            }
        }
    }
    assert_eq!(kinds, [true; 3]);
    assert_eq!(game.base.events.get(&8003), Some(&5));
    Ok(())
}

#[test]
fn losing_and_regaining_practice_keeps_creek_light() -> Result<()> {
    let mut game = test_game()?;
    game.restore_conditions(&[13, 11], &mut Vec::new())?;
    assert_eq!(game.trainer_bias(), -7);
    let mut rng = StdRng::seed_from_u64(7);
    for (bad, expected) in [(true, 0), (false, -4)] {
        let mut event = Data::get()?.system_event("training_fail")?.clone();
        event.choices[1].retain(|row| row.add_flags.as_ref().is_some_and(|flags| flags.bad_trainer == bad));
        game.apply_event(&event, 1, &mut rng)?;
        assert_eq!(game.uma().flags.ill.contains(Ill::BAD_TRAINER), bad);
        assert_eq!(game.trainer_bias(), expected);
    }
    Ok(())
}

#[test]
fn lucky_count_blocks_illness_once_and_charm_syncs_card_bonds() -> Result<()> {
    let mut game = test_game()?;
    game.base.uma.flags.lucky_count = 1;
    game.base.uma.flags.aijiao = true;
    let event = EventData {
        id: 42,
        person_index: Some(1),
        choices: vec![vec![EventChoice {
            value: ActionValue {
                friendship: 5,
                ..Default::default()
            },
            add_flags: Some(UmaFlags {
                ill: Ill::FAT,
                ..Default::default()
            }),
            ..Default::default()
        }]],
        ..Default::default()
    };
    let mut rng = StdRng::seed_from_u64(7);
    let before = game.clone();
    assert!(game.apply_event(&event, 1, &mut rng).is_err());
    assert_eq!(game, before);
    game.apply_event(&event, 0, &mut rng)?;
    assert_eq!(game.uma().flags.lucky_count, 0);
    assert!(game.uma().flags.ill.is_empty());
    assert_eq!(game.persons[1].friendship, before.persons[1].friendship + 7);
    assert_eq!(game.base.deck[1].friendship, game.persons[1].friendship);
    assert_eq!(game.persons[0], before.persons[0]);
    game.apply_event(&event, 0, &mut rng)?;
    assert!(game.uma().flags.ill.contains(Ill::FAT));
    Ok(())
}

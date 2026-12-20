//! 台服 12 月 17 日实录与分支边界。按事件前后的差值核对，不用随机种子猜实录选择。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::test_game;
use crate::game::training::displayed;
use crate::game::{Action, BuildPlan, Stage, TuckerChoices};

fn first_slot(card: u32) -> Result<IslandGame> {
    let fixture = test_game()?;
    let mut game = IslandGame::newgame(
        102902,
        &[card, 302604, 300624, 302634, 300194, 300214],
        fixture.base.inherit.clone(),
        &fixture.base.race_grades,
        fixture.data.clone(),
    )?;
    game.set_rule_master(17);
    Ok(game)
}

// 只推进其他回合的建设。首期高档按实录先建海之家，T7 可核对同训名单。
fn reach(game: &mut IslandGame, day: u8, rng: &mut StdRng) -> Result<()> {
    while (game.day()?, game.stage) != (day, Stage::Train) {
        let t = game.day()?;
        match game.stage {
            Stage::Plan if t == 3 && game.progress()?.view().deck_id == 3 => {
                game.choose_plan(&BuildPlan::ordered(&[10610, 10110, 10210])?)?;
            }
            Stage::Train => game.record_action(t, if (3..=60).contains(&t) { 60 } else { 0 }, false)?,
            _ => game.run_stage(&RandomTrainer, rng)?,
        }
        assert!(game.next());
    }
    Ok(())
}

fn change(game: &IslandGame, before: &IslandGame) -> [i32; 6] {
    let a = game.uma();
    let b = before.uma();
    std::array::from_fn(|i| {
        if i == 5 {
            a.skill_pt - b.skill_pt
        } else {
            displayed(a.five_status[i]) - displayed(b.five_status[i])
        }
    })
}

fn rates(game: &IslandGame) -> [f32; 6] {
    std::array::from_fn(|i| game.tucker_specialty_bp(i) as f32 / 10_000.0)
}

#[test]
fn t7_first_meeting_follows_the_island_action_and_only_partners_get_specialty() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(7);
    game.rules.repeat = 100;
    game.rules.unlock_low = 0;
    reach(&mut game, 7, &mut rng)?;
    game.reset_distribution();
    game.house = vec![0, 1, 2, 4, 5];
    for person in game.persons_mut() {
        person.is_hint = false;
    }
    game.uma_mut().motivation = 4;
    game.uma_mut().flags.aijiao = false;
    let absent = game.persons[3].friendship;
    let mut without = game.clone();
    without.house.pop();
    without.settle_training(&Action::IslandTrain, true, &mut rng)?;
    assert!(without.next());
    reach(&mut without, 8, &mut rng)?;
    assert_eq!(without.friend.out_state, FriendOutState::UnClicked);
    assert_eq!(without.persons[5].friendship, 32);
    assert_eq!(rates(&without), [1.0; 6]);

    game.settle_training(&Action::IslandTrain, true, &mut rng)?;
    assert_eq!(game.friend.out_state, FriendOutState::UnClicked);
    assert_eq!(game.persons[5].friendship, 32);
    assert_eq!(game.persons[3].friendship, absent + 10);
    assert!(game.next());
    let before = game.clone();
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(change(&game, &before), [6, 6, 6, 0, 0, 0]);
    assert_eq!((game.uma().max_vital, game.uma().motivation), (104, 5));
    assert_eq!(game.friend.out_state, FriendOutState::BeforeUnlock);
    assert_eq!((game.persons[5].friendship, game.base.deck[5].friendship), (42, 42));
    assert_eq!(rates(&game), [1.0; 6]);
    let paid = game.clone();
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game, paid);
    assert!(game.next());
    reach(&mut game, 8, &mut rng)?;
    assert_eq!(rates(&game), [1.6, 1.6, 1.6, 1.0, 1.6, 1.0]);
    Ok(())
}

#[test]
fn unlock_threshold_choices_and_new_year_once() -> Result<()> {
    let mut game = first_slot(302574)?;
    let mut rng = StdRng::seed_from_u64(20);
    game.friend.out_state = FriendOutState::BeforeUnlock;
    game.rules.unlock_low = 0;
    game.rules.unlock_high = 100;
    game.base.add_friendship(&mut game.persons, 0, 34);
    assert_eq!(game.persons[0].friendship, 59);
    game.base.turn = 18;
    assert!(game.tucker_unlock(&mut rng).is_none());
    assert_eq!(game.friend.out_state, FriendOutState::BeforeUnlock);
    game.base.add_friendship(&mut game.persons, 0, 1);
    game.uma_mut().vital = 50;
    game.base.turn = 19;
    let before = game.clone();
    let event = game.generate_events(&mut rng).pop().context("塔克解锁")?;
    assert_eq!(event.id, UNLOCK);
    game.apply_event(&event, 0, &mut rng)?;
    assert_eq!(change(&game, &before), [6, 6, 0, 6, 0, 0]);
    assert_eq!(game.uma().vital, 50);
    assert_eq!(game.hints.level(20038, 1), 5);

    let mut recover = before.clone();
    recover.tucker_choices.recover_on_unlock = true;
    recover.apply_event(&event, 0, &mut rng)?;
    assert_eq!(change(&recover, &before), [0, 0, 0, 0, 0, 13]);
    assert_eq!(recover.uma().vital, 82);
    assert_eq!(recover.hints.level(20038, 1), 0);
    for branch in [&game, &recover] {
        assert_eq!(branch.friend.out_state, FriendOutState::AfterUnlock);
        assert_eq!(branch.uma().flags.lucky_count, 1);
        assert_eq!(branch.persons[0].friendship, 65);
        assert_eq!(branch.persons[5].friendship, before.persons[5].friendship);
    }

    game.uma_mut().max_vital = 104;
    game.uma_mut().vital = 99;
    let unlocked = game.clone();
    game.base.turn = 24;
    let new_year = game.generate_events(&mut rng);
    assert_eq!(new_year.iter().map(|e| e.id).collect::<Vec<_>>(), [4009, NEW_YEAR]);
    game.apply_event(&new_year[1], 0, &mut rng)?;
    assert_eq!(change(&game, &unlocked), [13, 0, 0, 0, 0, 0]);
    assert_eq!(game.uma().vital, 104);
    assert_eq!(game.hints.level(20324, 1), 3);
    assert_eq!(game.persons[0].friendship, 70);
    let paid = game.clone();
    assert!(game.tucker_new_year().is_none());
    assert_eq!(game, paid);
    recover.uma_mut().vital = 50;
    recover.base.turn = 24;
    recover.apply_event(&new_year[1], 0, &mut rng)?;
    assert_eq!(recover.uma().vital, 74);
    Ok(())
}

#[test]
fn target_race_uses_up_the_two_sources_of_specialty() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(56);
    reach(&mut game, 56, &mut rng)?;
    game.reset_distribution();
    game.base.distribution[0] = vec![0, 1, 5];
    game.friend.out_state = FriendOutState::AfterUnlock;
    game.rules.repeat = 100;
    game.rules.great = 100;
    game.uma_mut().motivation = 3;
    game.uma_mut().five_status[1] = 1300;
    game.settle_training(&Action::Train(0), true, &mut rng)?;
    let before = game.clone();
    game.finish_tucker_training(&mut rng)?;
    assert_eq!(change(&game, &before), [0, 3, 0, 0, 0, 0]);
    assert_eq!(game.uma().motivation, 4);
    let mut ordinary = game.clone();
    ordinary.begin_tucker(58, &mut rng)?;
    assert_eq!(rates(&ordinary), [1.92, 1.92, 1.2, 1.2, 1.2, 1.0]);
    let mut base = ordinary.clone();
    base.tucker = Tucker::default();
    let weight = 100.0 + base.specialty_weight(0);
    assert!((100.0 + ordinary.specialty_weight(0) - weight * 1.92).abs() < 0.001);
    ordinary.rules.multiply_specialty = false;
    assert_eq!(rates(&ordinary), [1.8, 1.8, 1.2, 1.2, 1.2, 1.0]);
    assert!(game.next());
    reach(&mut game, 57, &mut rng)?;
    // reach 跳过此前的赛果，先补齐实录粉丝数再检查目标赛准入。
    game.set_fan_count(57, 93_253)?;
    assert_eq!(game.list_actions()?, [Action::TargetRace]);
    assert_eq!(rates(&game), [1.0; 6]);
    game.apply_root_action(&Action::TargetRace, &mut rng)?;
    assert!(game.next());
    reach(&mut game, 58, &mut rng)?;
    assert_eq!(rates(&game), [1.0; 6]);
    Ok(())
}

#[test]
fn repeats_without_ordinary_partners_and_misses_without_a_successful_session() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(62);
    reach(&mut game, 62, &mut rng)?;
    game.reset_distribution();
    game.base.distribution[4] = vec![5, 8, 9];
    game.friend.out_state = FriendOutState::AfterUnlock;
    game.rules.repeat = 100;
    game.rules.great = 0;
    game.uma_mut().motivation = 3;
    let mut failed = game.clone();
    failed.settle_training(&Action::Train(4), false, &mut rng)?;
    assert!(failed.next());
    reach(&mut failed, 63, &mut rng)?;
    assert_eq!(rates(&failed), [1.0; 6]);

    let bond = game.persons[5].friendship;
    game.settle_training(&Action::Train(4), true, &mut rng)?;
    assert_eq!(game.persons[5].friendship, bond + 4);
    let before = game.clone();
    assert!(game.next());
    reach(&mut game, 63, &mut rng)?;
    assert_eq!(change(&game, &before), [0, 6, 0, 0, 0, 0]);
    assert_eq!(game.uma().motivation, 3);
    assert_eq!(game.persons[5].friendship, bond + 4 + 5);
    assert_eq!(rates(&game), [1.0; 6]);
    Ok(())
}

#[test]
fn shared_specialty_checks_actual_slots_before_registering_once() -> Result<()> {
    let fixture = test_game()?;
    let mut game = IslandGame::newgame(
        102902,
        &[302574, 302604],
        fixture.base.inherit.clone(),
        &fixture.base.race_grades,
        fixture.data.clone(),
    )?;
    game.friend.out_state = FriendOutState::UnClicked;
    game.queue_tucker_training([1].into_iter())?;
    assert_eq!(game.tucker.next.shared, None);

    // 短卡组后的工作人员不占卡槽。若误标为支援卡，即使塔克没参训也要报错。
    game.persons[2].person_type = PersonType::Card;
    let err = game.queue_tucker_training([2].into_iter()).unwrap_err();
    assert_eq!(err.to_string(), "同训卡槽越界");
    assert_eq!(game.tucker, Tucker::default());

    game.queue_tucker_training([1, 0, 1].into_iter())?;
    assert_eq!(game.tucker.next.shared, Some([0, 60, 0, 0, 0, 0]));
    let queued = game.tucker.clone();
    let err = game.queue_tucker_training([0, usize::MAX].into_iter()).unwrap_err();
    assert_eq!(err.to_string(), "同训人头越界");
    let err = game.queue_tucker_training([0].into_iter()).unwrap_err();
    assert_eq!(err.to_string(), "塔克训练后事件重复登记");
    assert_eq!(game.tucker, queued);
    Ok(())
}

#[test]
fn outing_checks_the_target_race_before_the_next_chance_to_spend() -> Result<()> {
    let mut game = first_slot(302574)?;
    reach(&mut game, 33, &mut StdRng::seed_from_u64(83))?;
    game.set_fan_count(33, 100_000)?;
    game.friend.out_state = FriendOutState::AfterUnlock;
    let state = game.eval_state();
    assert_eq!((state.points, state.settled, state.tickets), (480, 300, 1));
    // T34 是目标赛，T35 才能用券。480 + 80 + 62 会提前过线，480 + 30 + 62 不会。
    assert!(game.projected_goal_race(34)?);
    assert_eq!(game.tucker_outing_preview()?.1, 0);
    game.set_card_levels([40, 50, 50, 50, 50, 50])?;
    assert_eq!(game.tucker_outing_preview()?.1, 30);
    Ok(())
}

#[test]
fn tucker_actual_level_controls_unlock_and_outing_at_fixed_limit_break() -> Result<()> {
    let mut game = first_slot(302574)?;
    game.use_taiwan_training()?;
    reach(&mut game, 8, &mut StdRng::seed_from_u64(83))?;
    game.friend.out_state = FriendOutState::AfterUnlock;
    for (level, passive, development) in [(29, 0, 30), (30, 60, 30), (40, 60, 30), (41, 60, 80)] {
        let mut branch = game.clone();
        branch.set_card_levels([level, 50, 50, 50, 50, 50])?;
        assert_eq!(branch.progress()?.view().deck_id, 3);
        assert_eq!(branch.tucker_outing_preview()?.1, development);
        branch.queue_tucker_training([0, 1].into_iter())?;
        assert_eq!(branch.tucker.next.shared, Some([0, passive, 0, 0, 0, 0]));
    }
    Ok(())
}

#[test]
fn tucker_card_level_controls_recovery_and_development_while_only_ssr_has_the_passive() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(8);
    for (card, stamina, recovery, points, shared) in [
        (101284, 40, 26, 30, 1.0),
        (302572, 43, 30, 30, 1.6),
        (302573, 44, 31, 80, 1.6),
        (302574, 45, 32, 80, 1.6),
    ] {
        let mut game = first_slot(card)?;
        game.use_taiwan_training()?;
        reach(&mut game, 8, &mut rng)?;
        game.friend.out_state = FriendOutState::AfterUnlock;
        game.reset_distribution();
        game.base.distribution[0] = vec![0, 1];
        let mut training = game.clone();
        training.rules.repeat = 0;
        training.settle_training(&Action::Train(0), true, &mut rng)?;
        assert!(training.next());
        reach(&mut training, 9, &mut rng)?;
        assert_eq!(rates(&training), [1.0, shared, 1.0, 1.0, 1.0, 1.0], "{card}");

        game.uma_mut().vital = 20;
        let before = game.clone();
        game.apply_root_action(&Action::TuckerOuting, &mut rng)?;
        assert_eq!(change(&game, &before), [0, stamina, 0, 0, 0, 3], "{card}");
        assert_eq!(game.uma().vital, 20 + recovery);
        assert_eq!(
            game.progress()?.view().points,
            before.progress()?.view().points + points
        );
        assert_eq!(game.persons[0].friendship, before.persons[0].friendship + 5);
        assert_eq!(game.persons[5].friendship, before.persons[5].friendship);
        assert!(game.next());
        reach(&mut game, 9, &mut rng)?;
        assert_eq!(rates(&game), [1.0, 1.2, 1.2, 1.2, 1.2, 1.0]);
    }
    Ok(())
}

#[test]
fn outings_with_independent_skills_and_no_t68_extra() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(32);
    game.set_tucker_choices(TuckerChoices {
        gain_development: [true, false, true, false, true],
        ..Default::default()
    });
    // 本体的五维、技能 Pt，回复量，发展 Pt，下一回合擅长位权重。T46 另核追加前后技能 Pt。
    let cases = [
        (32, [0, 45, 0, 0, 0, 0], 32, 80, 1.2),
        (41, [39, 0, 0, 0, 0, 0], 32, 0, 1.2),
        (46, [10, 10, 10, 10, 10, 13], 0, 80, 1.3),
        (55, [0, 19, 0, 19, 0, 0], 40, 0, 1.2),
        (68, [0, 0, 39, 0, 0, 0], 48, 0, 2.2),
    ];
    for (step, (day, mut expected, vital, points, rate)) in cases.into_iter().enumerate() {
        reach(&mut game, day, &mut rng)?;
        game.friend.out_state = FriendOutState::AfterUnlock;
        game.uma_mut().vital = 35;
        game.uma_mut().motivation = 4;
        if day == 46 {
            game.uma_mut().skill_pt = 1474;
            let mut body = game.clone();
            body.reward_tucker(5, Reward::outing(step, false)?)?;
            assert_eq!(body.uma().skill_pt, 1487);
            let mut recover = game.clone();
            recover.uma_mut().vital = 10;
            recover.tucker_choices.recover_on_third = true;
            recover.apply_root_action(&Action::TuckerOuting, &mut rng)?;
            assert_eq!(change(&recover, &game), [0, 0, 0, 0, 0, 3]);
            assert_eq!(recover.uma().vital, 90);
        }
        let before = game.clone();
        let (value, gain) = game.tucker_outing_preview()?;
        assert_eq!(game, before);
        game.apply_root_action(&Action::TuckerOuting, &mut rng)?;
        if day < 68 {
            expected[5] += 3;
        }
        assert_eq!(value.status_pt, expected);
        assert_eq!(value.vital, vital);
        assert_eq!(value.hint_level, game.uma().total_hints - before.uma().total_hints);
        assert_eq!(u32::from(gain), points);
        assert_eq!(change(&game, &before), expected, "T{day}");
        assert_eq!(game.uma().max_vital, 104);
        assert_eq!(game.uma().vital, 35 + vital);
        assert_eq!(game.uma().motivation, 5);
        assert_eq!(
            game.progress()?.view().points,
            before.progress()?.view().points + points
        );
        assert_eq!(game.friend.out_used.iter().filter(|&&used| used).count(), step + 1);
        if day == 46 {
            assert_eq!(game.uma().skill_pt, 1490);
        }
        assert_eq!(game.tucker.next.event, (rate * 100.0_f32).round() as u8 - 100);
        let paid = game.clone();
        assert!(game.apply_root_action(&Action::TuckerOuting, &mut rng).is_err());
        assert_eq!(game, paid);
        assert!(game.next());
        reach(&mut game, day + 1, &mut rng)?;
        let expected_rate = if day == 68 { 1.0 } else { rate };
        let mut expected = [expected_rate; 6];
        expected[5] = 1.0;
        assert_eq!(rates(&game), expected);
    }
    assert_eq!(game.hints.level(20365, 1), 2);
    assert_eq!(game.hints.level(20365, 2), 3);
    reach(&mut game, 71, &mut rng)?;
    assert!(!game.list_actions()?.contains(&Action::TuckerOuting));
    assert_eq!(rates(&game), [1.0; 6]);
    Ok(())
}

#[test]
fn failed_outing_keeps_the_action_and_retries_the_whole_reward() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(46);
    for (day, used) in [(41, 1), (46, 2)] {
        let mut game = test_game()?;
        reach(&mut game, day, &mut rng)?;
        game.friend.out_state = FriendOutState::AfterUnlock;
        game.friend.out_used[..used].fill(true);
        let mut expected = game.clone();
        expected.apply_root_action(&Action::TuckerOuting, &mut rng)?;
        let pt = game.uma().skill_pt;
        let hints = game.uma().total_hints;
        if day == 41 {
            game.uma_mut().total_hints = i32::MAX;
        } else {
            // 本体 +13 可以入账，追加 +3 溢出。
            game.uma_mut().skill_pt = i32::MAX - 14;
        }
        let unchanged = game.clone();
        assert!(game.apply_root_action(&Action::TuckerOuting, &mut rng).is_err());
        assert_eq!(game, unchanged);
        game.uma_mut().total_hints = hints;
        game.uma_mut().skill_pt = pt;
        game.apply_root_action(&Action::TuckerOuting, &mut rng)?;
        assert_eq!(game, expected);
    }
    Ok(())
}

#[test]
fn extra_uses_the_outing_day_and_level_not_the_construction_band() -> Result<()> {
    assert_eq!(Tucker::outing_extra(7, 50, true), None);
    assert_eq!(Tucker::outing_extra(8, 40, true), Some(30));
    assert_eq!(Tucker::outing_extra(8, 41, true), Some(80));
    assert_eq!(Tucker::outing_extra(60, 1, false), Some(0));
    assert_eq!(Tucker::outing_extra(60, 50, true), Some(80));
    assert_eq!(Tucker::outing_extra(61, 50, true), None);

    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(60);
    reach(&mut game, 60, &mut rng)?;
    game.friend.out_state = FriendOutState::AfterUnlock;
    let before = game.clone();
    game.apply_root_action(&Action::TuckerOuting, &mut rng)?;
    assert_eq!(game.progress()?.view().points, before.progress()?.view().points + 80);
    assert_eq!(game.uma().skill_pt, before.uma().skill_pt + 3);
    Ok(())
}

#[test]
fn ending_depends_on_meeting_and_completion_and_is_paid_once() -> Result<()> {
    let mut game = test_game()?;
    game.base.turn = 77;
    game.uma_mut().five_status = [1300; 5];
    game.uma_mut().skill_pt = 4059;
    for (state, count, gain, pt) in [
        (FriendOutState::UnClicked, 0, 0, 0),
        (FriendOutState::BeforeUnlock, 0, 5, 40),
        (FriendOutState::AfterUnlock, 4, 5, 40),
        (FriendOutState::AfterUnlock, 5, 9, 65),
    ] {
        let mut branch = game.clone();
        branch.friend.out_state = state;
        branch.friend.out_used[..count].fill(true);
        branch.finish_tucker()?;
        assert_eq!(change(&branch, &game), [gain, gain, 0, gain, 0, pt]);
        let paid = branch.clone();
        branch.finish_tucker()?;
        assert_eq!(branch, paid);
    }
    Ok(())
}

#[test]
fn third_outing_does_not_lose_one_unit_of_specialty_weight() -> Result<()> {
    let mut game = test_game()?;
    game.base.deck[0] = SupportCard::new(200334)?;
    game.specialty.fill(0);
    assert_eq!(game.specialty_weight(0), 80.0);
    game.tucker.active.event = 30;
    assert_eq!(100 + game.specialty_weight(0) as i32, 234);
    Ok(())
}

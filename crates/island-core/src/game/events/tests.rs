//! 事件按阶段验收。用已知发展 Pt 驱动建设，不为实录中的随机灵感指定未来结果。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::{FriendOutState, Game, PersonType};
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::replay::{GAINS, SPENT, game_for_replay, plan};
use crate::game::training::displayed;
use crate::game::{BuildPlan, Stage};

pub(super) fn known_turn(game: &mut IslandGame, rng: &mut StdRng) -> Result<()> {
    let day = game.day()?;
    match game.stage {
        Stage::Plan => game.choose_plan(&BuildPlan::ordered(plan(if day == 3 { day } else { day + 1 }))?),
        Stage::Train if matches!(day, 74 | 76 | 78) => game.apply_root_action(&Action::FinalRace, rng),
        Stage::Train => {
            let gain = GAINS.iter().flatten().nth(usize::from(day - 1)).copied().unwrap_or(0);
            game.record_turn(day, gain, SPENT.contains(&day))
        }
        _ => game.run_fixture_stage(&RandomTrainer, rng),
    }
}

// 只有 30019 有灵感池，整组属性恒为速 1、力 1、根 6，无随机技能。
fn stat_deck() -> Result<IslandGame> {
    let base = game_for_replay()?;
    let mut game = IslandGame::newgame(
        102902,
        &[300194, 302574],
        base.base.inherit.clone(),
        &base.base.race_grades,
        base.data.clone(),
    )?;
    game.set_rule_master(11);
    Ok(game)
}

fn delta(game: &IslandGame, before: &IslandGame) -> [i32; 6] {
    std::array::from_fn(|i| {
        if i == 5 {
            game.uma().skill_pt - before.uma().skill_pt
        } else {
            displayed(game.uma().five_status[i]) - displayed(before.uma().five_status[i])
        }
    })
}

#[test]
fn ten_construction_rewards_five_reviews_and_scenario_ending_pay_once() -> Result<()> {
    let mut game = stat_deck()?;
    let mut rng = StdRng::seed_from_u64(7);
    let mut nodes = Vec::new();
    let mut reviews = 0;
    loop {
        let (day, stage) = (game.day()?, game.stage);
        let before = game.clone();
        known_turn(&mut game, &mut rng)?;
        let gain = delta(&game, &before);
        match stage {
            Stage::Review => {
                let (s, pt) = [(10, 60), (15, 120), (20, 150), (25, 200), (35, 300)][reviews];
                assert_eq!(gain, [s + 1, s, s + 1, s + 6, s, pt]);
                reviews += 1;
                assert_eq!(game.view().great_reviews, reviews as u8);
                let paid = game.clone();
                assert!(game.run_stage(&RandomTrainer, &mut rng).is_err());
                assert_eq!(game, paid);
            }
            Stage::End if day == 74 => assert_eq!(gain, [13, 13, 13, 13, 13, 52]),
            Stage::End if day == 76 => assert_eq!(gain, [13, 13, 13, 13, 13, 78]),
            Stage::End if day == 78 => {
                assert_eq!(gain, [68, 68, 68, 68, 68, 644]);
                assert_eq!(game.hints().level(21036, 2), 1);
            }
            Stage::End if day == 65 => {
                assert_eq!(before.hints().level(20046, 2), 0);
                assert_eq!(game.hints().level(20046, 2), 1);
                assert_eq!(gain, [0; 6]);
            }
            Stage::Begin if day == 65 => {
                assert_eq!(game.progress()?.view().tickets, 3);
                assert_eq!(game.hints().level(20046, 2), 0);
            }
            Stage::Begin if matches!(day, 1 | 25 | 31 | 49 | 55) => {
                let pt = match day {
                    1 => 120,
                    25 => 20,
                    49 => 35,
                    _ => 1,
                };
                assert_eq!(gain, [0, 0, 0, 0, 0, pt]);
            }
            _ if gain != [0; 6] => {
                assert_eq!(gain, [1, 0, 1, 6, 0, 0]);
                assert_eq!(stage, if day == 41 { Stage::Begin } else { Stage::End });
                assert_eq!(game.persons[0].friendship, before.persons[0].friendship);
                nodes.push(day);
            }
            _ => {}
        }
        if matches!(stage, Stage::Begin | Stage::End) {
            let paid = game.clone();
            game.run_stage(&RandomTrainer, &mut rng)?;
            assert_eq!(game, paid, "T{day} {stage:?} 重复入账或消耗了随机数");
        }
        if !game.next() {
            break;
        }
    }
    assert_eq!(nodes, [6, 10, 15, 18, 28, 30, 41, 44, 52, 56]);
    assert_eq!(reviews, 5);
    assert_eq!(game.hints().level(20051, 2), 1);
    assert_eq!(game.hints().level(20051, 1), 0);
    Ok(())
}

#[test]
fn five_lower_reviews_use_their_own_rewards_and_skip_pj_growth() -> Result<()> {
    let mut game = stat_deck()?;
    let mut rng = StdRng::seed_from_u64(22);
    let mut reviews = 0;
    loop {
        let day = game.day()?;
        if game.stage == Stage::Train && matches!(day, 74 | 76 | 78) {
            game.apply_root_action(&Action::FinalRace, &mut rng)?;
        } else if game.stage == Stage::Train {
            game.record_turn(day, 0, false)?;
        } else {
            let before = game.clone();
            game.run_fixture_stage(&RandomTrainer, &mut rng)?;
            if game.stage == Stage::Review {
                let (s, pt) = [(5, 30), (10, 60), (15, 75), (20, 100), (25, 150)][reviews];
                assert_eq!(delta(&game, &before), [s + 1, s, s + 1, s + 6, s, pt]);
                assert_eq!(game.persons, before.persons);
                reviews += 1;
            }
            if game.stage == Stage::End && day == 78 {
                assert_eq!(delta(&game, &before), [58, 58, 58, 58, 58, 524]);
                assert_eq!(game.hints().level(21036, 1), 3);
                assert_eq!(game.hints().level(21036, 2), 0);
            }
        }
        if !game.next() {
            break;
        }
    }
    assert_eq!(reviews, 5);
    assert_eq!(game.view().great_reviews, 0);
    assert_eq!(game.review_levels, 0);
    assert_eq!(game.hints().level(20051, 1), 2);
    assert_eq!(game.hints().level(20051, 2), 0);
    assert_eq!(
        game.persons.iter().filter(|p| p.person_type == PersonType::Npc).count(),
        6
    );
    Ok(())
}

#[test]
fn first_lower_review_cannot_be_erased_by_four_great_reviews() -> Result<()> {
    let mut game = stat_deck()?;
    let mut rng = StdRng::seed_from_u64(19);
    loop {
        let day = game.day()?;
        match game.stage {
            Stage::Train if matches!(day, 74 | 76 | 78) => game.apply_root_action(&Action::FinalRace, &mut rng)?,
            Stage::Train => game.record_turn(day, if (13..=60).contains(&day) { 100 } else { 0 }, false)?,
            _ => game.run_fixture_stage(&RandomTrainer, &mut rng)?,
        }
        if !game.next() {
            break;
        }
    }
    assert_eq!(game.view().great_reviews, 4);
    assert_eq!(game.hints().level(20051, 2), 1);
    assert_eq!(game.hints().level(21036, 1), 3);
    Ok(())
}

#[test]
fn t78_race_scenario_and_completed_friend_awards_do_not_repeat() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(78);
    while game.day()? != 78 || game.stage != Stage::Train {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.friend.out_state = FriendOutState::AfterUnlock;
    game.friend.out_used.fill(true);
    game.base.uma.five_status = [1476, 1339, 1251, 1216, 892].map(|v: i32| v + (v - 1200).max(0));
    game.base.uma.skill_pt = 3410;
    let before = game.clone();
    game.apply_root_action(&Action::FinalRace, &mut rng)?;
    assert_eq!(delta(&game, &before), [0; 6]);
    assert!(game.next());
    // 让第三笔奖励溢出，保证此前的赛后、结局和随机流均可重试。
    game.base.uma.skill_pt = i32::MAX - 650;
    let unpaid = game.clone();
    let error = game.run_fixture_stage(&RandomTrainer, &mut rng).unwrap_err();
    assert!(error.to_string().contains("技能 Pt 溢出"));
    assert_eq!(game, unpaid);
    game.base.uma.skill_pt = before.uma().skill_pt;
    game.run_fixture_stage(&RandomTrainer, &mut rng)?;
    // 只计已模拟的决赛 +104、剧本结局 +540、塔克 +65。记者及角色事件另算。
    assert_eq!(delta(&game, &before), [42, 42, 33, 42, 68, 709]);
    assert_eq!(game.hints().level(21036, 2), 1);
    let paid = game.clone();
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game, paid);
    assert!(!game.next());
    Ok(())
}

#[test]
fn t15_spend_then_build_then_training_hint_then_tucker() -> Result<()> {
    let mut game = stat_deck()?;
    let mut rng = StdRng::seed_from_u64(15);
    while game.day()? != 15 || game.stage != Stage::Train {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.reset_distribution();
    game.house = vec![0, 1];
    game.persons[0].is_hint = true;
    game.persons[0].friendship = 50;
    game.base.deck[0].friendship = 50;
    game.rules.repeat = 100;
    game.friend.out_state = FriendOutState::AfterUnlock;
    let old = game.progress()?.built();
    game.settle_training(&Action::IslandTrain, true, &mut rng)?;
    assert_eq!(game.progress()?.view().tickets, 0);
    assert_eq!(game.persons[0].friendship, 60);
    assert!(game.next());
    let before = game.clone();
    game.run_fixture_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game.progress()?.built(), old);
    assert_eq!(game.progress()?.view().tickets, 1);
    assert_eq!(game.persons[0].friendship, 65);
    assert_eq!(delta(&game, &before), [2, 6, 2, 12, 0, 0]);
    let paid = game.clone();
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game, paid);
    Ok(())
}

#[test]
fn failure_penalty_uses_the_pre_action_rate_and_only_runs_at_end() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(6);
    for (train, vital, rate, loss, mood, hp) in [(0, 35, 28, 5, 3, 35), (0, 34, 30, 30, 2, 44), (4, 10, 50, 0, 4, 15)] {
        let mut game = game_for_replay()?;
        game.run_fixture_stage(&RandomTrainer, &mut rng)?;
        assert!(game.next());
        game.reset_distribution();
        game.base.uma.vital = vital;
        game.base.uma.motivation = 4;
        let action = Action::Train(train);
        assert_eq!(game.training_preview(&action)?.failure_rate, rate);
        let start = game.clone();
        game.settle_training(&action, false, &mut rng)?;
        assert_eq!(delta(&game, &start), [0; 6]);
        assert_eq!(game.base.uma.motivation, 4);
        assert!(game.next());
        game.run_fixture_stage(&RandomTrainer, &mut rng)?;
        let change = delta(&game, &start);
        assert_eq!(change.iter().sum::<i32>(), -loss);
        if rate == 30 {
            assert!(matches!(change[0], -10 | -20));
            assert!(change[..5].iter().filter(|&&value| value < 0).count() >= 2);
        } else {
            assert_eq!(change[0], -loss);
        }
        assert_eq!((game.base.uma.vital, game.base.uma.motivation), (hp, mood));
        assert_eq!(game.base.deck, start.base.deck);
        let paid = game.clone();
        game.run_stage(&RandomTrainer, &mut rng)?;
        assert_eq!(game, paid);
    }
    Ok(())
}

#[test]
fn camp_recovery_is_identical_in_summer_and_ura() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(37);
    let mut game = game_for_replay()?;
    loop {
        if game.stage == Stage::Train && matches!(game.day()?, 37 | 61 | 73) {
            let mut copy = game.clone();
            copy.base.uma.vital = 22;
            copy.base.uma.motivation = 3;
            let points = copy.progress()?.view().points;
            copy.apply_root_action(&Action::CampOuting, &mut rng)?;
            assert!(copy.next());
            copy.run_fixture_stage(&RandomTrainer, &mut rng)?;
            assert_eq!((copy.base.uma.vital, copy.base.uma.motivation), (62, 4));
            assert_eq!(copy.progress()?.view().points, points);
        }
        if game.day()? == 73 && game.stage == Stage::Train {
            break;
        }
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    Ok(())
}

#[test]
fn replay_thirteen_wins_with_separate_development_and_chair_rewards() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(31);
    let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
    assert_eq!(game.uma().race_bonus, 31);
    let mut count = 0;
    let mut total = 0;
    for (t, pt, attributes, gain) in [
        (12, 39, 3, 60),
        (23, 58, 5, 61),
        (31, 58, 5, 62),
        (34, 58, 5, 62),
        (38, 45, 4, 62),
        (44, 58, 5, 62),
        (54, 58, 5, 63),
        (57, 58, 5, 63),
        (69, 58, 5, 0),
        (70, 58, 5, 0),
        (74, 52, 5, 0),
        (76, 78, 5, 0),
        (78, 104, 5, 0),
    ] {
        while game.day()? != t || game.stage != Stage::Train {
            known_turn(&mut game, &mut rng)?;
            assert!(game.next());
        }
        let action = if t < 73 { Action::TargetRace } else { Action::FinalRace };
        assert_eq!(game.list_actions()?.as_slice(), std::slice::from_ref(&action));
        if t == 12 {
            game.set_fan_count(t, 200_000)?;
        }
        let before = game.clone();
        let points = before.progress()?.view().points;
        if t == 12 {
            assert!(game.set_target_race_grade(t, 1).is_err());
            assert_eq!(game, before);
        }
        game.apply_root_action(&action, &mut rng)?;
        assert_eq!(game.view().fans, None);
        assert_eq!(game.progress()?.view().points, points);
        assert!(game.next());
        // 只检查赛后固定部分。T44 建设与 T78 结局由完整事件路径另行验证。
        let mut fixed = game.clone();
        let outcome = fixed.fixture_outcome()?;
        let pending = fixed.event_progress.action.context("待发赛后奖励")?;
        fixed.after_action(pending, outcome)?;
        fixed.credit_finish(t)?;
        let change = delta(&fixed, &before);
        assert_eq!(change[5], pt, "T{t}");
        assert_eq!(change[..5].iter().filter(|&&v| v != 0).count(), attributes);
        assert_eq!(
            change[..5].iter().sum::<i32>(),
            attributes as i32 * if t < 73 { 3 } else { 13 }
        );
        let bond = fixed.persons[chair].friendship - before.persons[chair].friendship;
        assert_eq!(bond, if t < 73 { 4 } else { 0 });
        assert_eq!(fixed.progress()?.view().points, points + gain);
        game.run_fixture_stage(&RandomTrainer, &mut rng)?;
        assert_eq!(game.persons[chair].friendship, fixed.persons[chair].friendship);
        if t != 78 {
            assert_eq!(delta(&game, &before)[5], pt, "T{t} 到 End 后的技能 Pt");
        }
        assert_eq!(game.progress()?.view().points, points + gain);
        if t == 44 {
            assert_eq!(game.progress()?.view().settled, 600);
            assert_eq!(game.progress()?.view().tickets, 1);
        }
        let paid = game.clone();
        game.run_stage(&RandomTrainer, &mut rng)?;
        assert_eq!(game, paid);
        count += 1;
        total += pt;
    }
    assert_eq!((count, total), (13, 782));
    Ok(())
}

#[test]
fn voluntary_races_use_the_active_house_and_charge_vital_once() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(29);
    let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
    for (day, gain) in [(29, 62), (49, 63)] {
        while game.day()? != day || game.stage != Stage::Train {
            known_turn(&mut game, &mut rng)?;
            assert!(game.next());
        }
        // 用副本参赛，保留实录的后续建设日程。
        let mut race = game.clone();
        race.base.uma.vital = 72;
        race.set_fan_count(day, 50_000)?;
        race.set_race_entries(day, &[if day == 29 { 169 } else { 6 }])?;
        assert_eq!(race.base.race_grade(), Some(2));
        race.apply_root_action(&Action::Race, &mut rng)?;
        assert_eq!(race.uma().vital, 72);
        assert!(race.next());
        race.run_fixture_stage(&RandomTrainer, &mut rng)?;
        let change = delta(&race, &game);
        assert_eq!(change[5], 45);
        assert_eq!(change[..5].iter().sum::<i32>(), 10);
        assert_eq!(race.persons[chair].friendship, game.persons[chair].friendship);
        assert_eq!(race.progress()?.view().points, game.progress()?.view().points + gain);
        assert_eq!(race.uma().vital, 57);
        let paid = race.clone();
        race.run_stage(&RandomTrainer, &mut rng)?;
        assert_eq!(race, paid);
    }
    Ok(())
}

#[test]
fn failed_debut_keeps_the_known_result_for_retry() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(12);
    while game.day()? != 12 || game.stage != Stage::Train {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.apply_root_action(&Action::TargetRace, &mut rng)?;
    assert!(game.next());
    let mut expected = game.clone();
    expected.run_fixture_stage(&RandomTrainer, &mut rng)?;
    let pt = game.uma().skill_pt;
    // 已知奖励先处理五维，再使技能 Pt 溢出，验证整笔回滚。
    game.base.uma.skill_pt = i32::MAX;
    let pending = game.clone();
    assert!(game.run_fixture_stage(&RandomTrainer, &mut rng).is_err());
    assert_eq!(game, pending);
    game.base.uma.skill_pt = pt;
    game.run_fixture_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game, expected);
    assert_eq!(game.uma().skill_pt - pt, 39);
    assert_eq!(game.progress()?.view().points, 624);
    Ok(())
}

#[test]
fn failed_review_keeps_the_pending_result_and_random_stream() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(12);
    while game.stage != Stage::Review {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.base.uma.vital = 40;
    let mut expected = game.clone();
    expected.run_stage(&RandomTrainer, &mut rng)?;
    let skill_pt = game.uma().skill_pt;
    game.base.uma.skill_pt = i32::MAX;
    let pending = game.clone();
    assert!(game.run_stage(&RandomTrainer, &mut rng).is_err());
    assert_eq!(game, pending);
    game.base.uma.skill_pt = skill_pt;
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game, expected);
    Ok(())
}

#[test]
fn t74_race_crosses_1200_after_scaling() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(1);
    while game.day()? != 74 || game.stage != Stage::Train {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.base.uma.five_status = [1424, 1315, 1229, 1189, 859].map(|v: i32| v + (v - 1200).max(0));
    let before = game.clone();
    game.apply_root_action(&Action::FinalRace, &mut rng)?;
    assert!(game.next());
    game.run_fixture_events(74)?;
    assert_eq!(delta(&game, &before), [6, 6, 6, 12, 13, 52]);
    Ok(())
}

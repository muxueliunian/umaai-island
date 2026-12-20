//! 事件按阶段验收。用已知发展 Pt 驱动建设，不为实录中的随机灵感指定未来结果。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::Ill;
use umasim::game::{FriendOutState, Game, PersonType};
use umasim::search::FlatSearchGame;
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::test_game;
use crate::game::training::displayed;
use crate::game::{BuildPlan, Stage};

// 每行一期。含比赛与外出事件，期末取提交评价会前的实结。T61 起不再获得发展 Pt。
const GAINS: [[u16; 12]; 5] = [
    [0, 0, 78, 78, 0, 84, 75, 84, 0, 93, 72, 60],
    [88, 81, 88, 88, 81, 116, 69, 88, 75, 105, 61, 82],
    [85, 92, 117, 92, 128, 117, 62, 80, 109, 62, 109, 136],
    [93, 62, 85, 117, 0, 85, 136, 62, 99, 80, 117, 117],
    [113, 121, 153, 121, 96, 63, 0, 153, 63, 103, 89, 113],
];
const SPENT: [u8; 12] = [7, 15, 18, 22, 29, 36, 43, 51, 56, 65, 66, 71];

fn plan(t: u8) -> &'static [u16] {
    match t {
        3..=12 => &[10610, 10110, 10210],
        13..=24 => &[10620, 10120, 10220],
        25..=36 => &[10630, 10410, 10310, 10132],
        37..=48 => &[10142, 10231, 10320, 10420, 10510],
        49..=60 => &[10152, 10241, 10331, 10431],
        _ => &[],
    }
}

pub(super) fn known_turn(game: &mut IslandGame, rng: &mut StdRng) -> Result<()> {
    let day = game.day()?;
    match game.stage {
        Stage::Plan => game.choose_plan(&BuildPlan::ordered(plan(if day == 3 { day } else { day + 1 }))?),
        Stage::Train if matches!(day, 74 | 76 | 78) => game.apply_root_action(&Action::FinalRace, rng),
        Stage::Train => {
            let gain = GAINS.iter().flatten().nth(usize::from(day - 1)).copied().unwrap_or(0);
            game.record_action(day, gain, SPENT.contains(&day))
        }
        _ => game.run_stage(&RandomTrainer, rng),
    }
}

// 只有 30019 有灵感池，整组属性恒为速 1、力 1、根 6，无随机技能。
fn stat_deck() -> Result<IslandGame> {
    let base = test_game()?;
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
    assert_eq!(game.uma().race_bonus, 10);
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
            Stage::End if day == 74 => assert_eq!(gain, [11, 11, 11, 11, 11, 44]),
            Stage::End if day == 76 => assert_eq!(gain, [11, 11, 11, 11, 11, 66]),
            Stage::End if day == 78 => {
                assert_eq!(gain, [71, 71, 71, 71, 71, 648]);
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
            Stage::Begin if day == 1 => assert_eq!(gain, [0, 0, 0, 0, 0, 120]),
            _ if game.progress()?.view().settled > before.progress()?.view().settled => {
                // T41 同时可能发生普通剧情，独立检查建设发放的属性。
                let gain = if stage == Stage::Begin {
                    let mut node = before.clone();
                    assert!(node.progress_mut()?.begin(day)?);
                    node.award_support_hint(&mut rng)?;
                    delta(&node, &before)
                } else {
                    gain
                };
                assert_eq!(gain, [1, 0, 1, 6, 0, 0]);
                assert_eq!(stage, if day == 41 { Stage::Begin } else { Stage::End });
                if stage == Stage::End {
                    assert_eq!(game.persons[0].friendship, before.persons[0].friendship);
                }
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
            game.record_action(day, 0, false)?;
        } else {
            let before = game.clone();
            game.run_stage(&RandomTrainer, &mut rng)?;
            if game.stage == Stage::Review {
                let (s, pt) = [(5, 30), (10, 60), (15, 75), (20, 100), (25, 150)][reviews];
                assert_eq!(delta(&game, &before), [s + 1, s, s + 1, s + 6, s, pt]);
                assert_eq!(game.persons, before.persons);
                reviews += 1;
            }
            if game.stage == Stage::End && day == 78 {
                assert_eq!(delta(&game, &before), [61, 61, 61, 61, 61, 528]);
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
            Stage::Train => game.record_action(day, if (13..=60).contains(&day) { 100 } else { 0 }, false)?,
            _ => game.run_stage(&RandomTrainer, &mut rng)?,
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
    let mut game = test_game()?;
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
    game.run_stage(&RandomTrainer, &mut rng)?;
    // 决赛 +104、剧本结局 +540、塔克 +65、角色结局 +20。
    // 已过 1200 的维度分别取决赛 6、剧本 27、塔克 9（速耐根）和角色结局 2。
    assert_eq!(delta(&game, &before), [44, 44, 35, 44, 73, 729]);
    assert_eq!(game.hints().level(21036, 2), 1);
    let paid = game.clone();
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(game, paid);
    assert!(!game.next());
    game.on_simulation_end(&RandomTrainer, &mut rng)?;
    assert_eq!(game, paid);
    assert!(!game.career_failed());
    assert_eq!(game.base.events.get(&5011), Some(&1));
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
    game.run_stage(&RandomTrainer, &mut rng)?;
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
fn injury_probabilities_are_percentages_of_the_first_choice() -> Result<()> {
    let _game = test_game()?;
    let data = Data::get()?;
    let mut light = data.system_event("training_fail")?.clone();
    assert_eq!(bad_trainer_probability(&light)?, 0.33);
    assert_eq!(bad_trainer_probability(data.system_event("training_fail_low")?)?, 0.50);
    light.choices[0].swap(0, 1);
    light.choices[0][0].prob = 27;
    assert_eq!(bad_trainer_probability(&light)?, 0.27);
    for rate in [-1, 101] {
        light.choices[0][0].prob = rate;
        assert!(bad_trainer_probability(&light).is_err());
    }
    light.choices[0].remove(0);
    assert!(bad_trainer_probability(&light).is_err());
    assert!(IslandGame::injury_branches(0, 101).is_err());
    assert!(IslandGame::injury_branches(4, 39).is_err());
    Ok(())
}

fn failed_training(train: u8, vital: i32, rate: u8) -> Result<IslandGame> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(6);
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert!(game.next());
    game.reset_distribution();
    game.base.uma.vital = vital;
    game.base.uma.motivation = 5;
    game.base.uma.five_status = [1210; 5];
    let action = Action::Train(train);
    assert_eq!(game.training_preview(&action)?.failure_rate, rate);
    let before = game.clone();
    let untouched = rng.clone();
    game.settle_training(&action, false, &mut rng)?;
    assert_eq!(rng, untouched);
    assert_eq!(game.base.uma.five_status, before.base.uma.five_status);
    assert_eq!(game.base.uma.flags, before.base.uma.flags);
    assert_eq!(game.base.uma.motivation, 5);
    assert_eq!(game.base.deck, before.base.deck);
    assert!(game.next());
    Ok(game)
}

#[test]
fn same_39_percent_panel_can_give_both_injuries_and_only_hits_spend_luck() -> Result<()> {
    let root = failed_training(0, 30, 39)?;
    assert_eq!(root.uma().vital, 30);
    assert_eq!(root.outcome, TurnOutcome::Injury { train: 0, rate: 39 });
    let mut seen = [[false; 2]; 2];
    let mut overlap = false;
    let mut clinic = None;
    let mut decision = StdRng::seed_from_u64(91);
    let untouched = decision.clone();
    for seed in 0..64 {
        let mut branch = root.clone();
        branch.set_rule_master(seed);
        // 即使行动后的体力对应零失败率，End 仍按原面板判伤。
        branch.base.uma.vital = 70;
        branch.restore_conditions(&[11, 12], &mut Vec::new())?;
        let mut streams = branch.clone().base.take_rule_streams()?;
        let severe = streams.event.random_bool(0.39);
        let mut stats = [1210; 5];
        stats[0] = if severe { 1200 } else { 1204 };
        if severe {
            for i in rand::seq::index::sample(&mut streams.event, 5, 2).iter() {
                stats[i] -= 10;
            }
            overlap |= stats[0] == 1190;
        }
        let hit = streams.event.random_bool(if severe { 0.50 } else { 0.33 });
        seen[usize::from(severe)][usize::from(hit)] = true;
        for lucky in [0, 2] {
            let mut game = branch.clone();
            game.base.uma.flags.lucky_count = lucky;
            game.run_stage(&RandomTrainer, &mut decision)?;
            assert_eq!(game.clone().base.take_rule_streams()?, streams);
            assert_eq!(game.strategy, branch.strategy);
            assert_eq!(decision, untouched);
            assert_eq!(game.uma().five_status, stats);
            assert_eq!(game.uma().vital, if severe { 80 } else { 70 });
            assert_eq!(game.uma().motivation, if severe { 2 } else { 4 });
            let ill = hit && lucky == 0;
            assert_eq!(game.uma().flags.good_trainer, !ill);
            assert_eq!(game.uma().flags.bad_trainer, ill);
            assert_eq!(game.uma().flags.ill.contains(Ill::BAD_TRAINER), ill);
            assert_eq!(game.trainer_bias(), if ill { 4 } else { -3 });
            assert_eq!(game.uma().flags.lucky_count, lucky - i32::from(hit && lucky > 0));
            let paid = game.clone();
            game.run_stage(&RandomTrainer, &mut decision)?;
            assert_eq!(game, paid);
            if ill {
                clinic = Some(game);
            }
        }
    }
    assert_eq!(seen, [[true; 2]; 2]);
    assert!(overlap);
    let mut game = clinic.context("缺少练习下手样本")?;
    game.set_rule_master(root.rule_master().context("规则种子")?);
    assert!(game.next());
    game.run_stage(&RandomTrainer, &mut decision)?;
    assert!(game.next());
    assert!(game.list_actions()?.contains(&Action::Clinic));
    game.apply_root_action(&Action::Clinic, &mut decision)?;
    assert!(!game.uma().flags.bad_trainer);
    assert!(game.uma().flags.ill.is_empty());
    assert_eq!(game.trainer_bias(), 2);
    // 再获得练习上手○时，原先的◎已失效，和微小的裂痕抵消。
    let mut event = Data::get()?.system_event("training_fail")?.clone();
    event.choices[1].retain(|row| row.add_flags.as_ref().is_some_and(|flags| flags.good_trainer));
    game.apply_event(&event, 1, &mut decision)?;
    assert_eq!(game.trainer_bias(), 0);
    Ok(())
}

#[test]
fn wisdom_failure_only_recovers_without_an_end_draw() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(91);
    let mut wisdom = failed_training(4, 10, 50)?;
    assert_eq!(wisdom.uma().vital, 15);
    let before = wisdom.clone();
    wisdom.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(wisdom.base, before.base);
    Ok(())
}

#[test]
fn camp_recovery_is_identical_in_summer_and_ura() -> Result<()> {
    let mut rng = StdRng::seed_from_u64(37);
    let mut game = test_game()?;
    loop {
        if game.stage == Stage::Train && matches!(game.day()?, 37 | 61 | 73) {
            let mut copy = game.clone();
            copy.base.uma.vital = 22;
            copy.base.uma.motivation = 3;
            let points = copy.progress()?.view().points;
            copy.apply_root_action(&Action::CampOuting, &mut rng)?;
            assert!(copy.next());
            copy.run_stage(&RandomTrainer, &mut rng)?;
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
fn thirteen_wins_with_separate_development_and_chair_rewards() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(31);
    let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
    assert_eq!(game.uma().race_bonus, 31);
    let mut count = 0;
    let mut total = 0;
    for (t, pt, attributes, gain) in [
        (12, 87, 5, 60),
        (23, 87, 5, 61),
        (31, 87, 5, 62),
        (34, 87, 5, 62),
        (38, 87, 5, 62),
        (44, 87, 5, 62),
        (54, 87, 5, 63),
        (57, 87, 5, 63),
        (69, 87, 5, 0),
        (70, 87, 5, 0),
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
        assert_eq!(game.view().fans, before.view().fans);
        assert_eq!(game.progress()?.view().points, points);
        assert!(game.next());
        // 只检查赛后固定部分。T44 建设与 T78 结局由完整事件路径另行验证。
        let mut fixed = game.clone();
        fixed.after_action(&mut rng)?;
        let award = fixed.base.unresolved_events.pop().context("赛奖")?;
        fixed.apply_event(&award, 0, &mut rng)?;
        let change = delta(&fixed, &before);
        assert_eq!(change[5], pt, "T{t}");
        assert_eq!(change[..5].iter().filter(|&&v| v != 0).count(), attributes);
        assert_eq!(
            change[..5].iter().sum::<i32>(),
            attributes as i32 * if t < 73 { 9 } else { 13 }
        );
        let bond = fixed.persons[chair].friendship - before.persons[chair].friendship;
        assert_eq!(bond, if t < 73 { 4 } else { 0 });
        assert_eq!(fixed.progress()?.view().points, points + gain);
        game.run_stage(&RandomTrainer, &mut rng)?;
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
    assert_eq!((count, total), (13, 1104));
    Ok(())
}

#[test]
fn voluntary_races_use_the_active_house_and_charge_vital_once() -> Result<()> {
    let mut game = test_game()?;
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
        let trainer = crate::IslandTrainer::new(crate::IslandConfig::parse("sample_order = [0]", None)?);
        race.run_stage(&trainer, &mut rng)?;
        let change = delta(&race, &game);
        assert_eq!(change[5], 45);
        let stats = change[..5].iter().sum::<i32>();
        if day == 49 {
            assert!(matches!(stats, 10 | 35 | 60));
        } else {
            assert_eq!(stats, 10);
        }
        assert_eq!(race.persons[chair].friendship, game.persons[chair].friendship);
        assert_eq!(race.progress()?.view().points, game.progress()?.view().points + gain);
        if day == 49 {
            assert_eq!(race.base.events.get(&4011), Some(&1));
        } else {
            assert_eq!(race.uma().vital, 57);
        }
        let paid = race.clone();
        race.run_stage(&trainer, &mut rng)?;
        assert_eq!(race, paid);
    }
    Ok(())
}

#[test]
fn overflowing_race_fans_fail_before_recording_a_winner() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(12);
    while game.day()? != 12 || game.stage != Stage::Train {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.set_fan_count(12, u32::MAX)?;
    game.apply_root_action(&Action::TargetRace, &mut rng)?;
    assert!(game.next());
    let before = game.clone();
    assert!(game.run_stage(&RandomTrainer, &mut rng).is_err());
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn review_rejects_skill_overflow_and_restores_stream_ownership() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(12);
    while game.stage != Stage::Review {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.base.uma.skill_pt = i32::MAX;
    let err = game.run_stage(&RandomTrainer, &mut rng).unwrap_err();
    assert!(err.to_string().contains("技能 Pt 溢出"));
    assert!(game.base.take_rule_streams().is_ok());
    Ok(())
}

#[test]
fn t74_race_crosses_1200_after_scaling() -> Result<()> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(1);
    while game.day()? != 74 || game.stage != Stage::Train {
        known_turn(&mut game, &mut rng)?;
        assert!(game.next());
    }
    game.base.uma.five_status = [1424, 1315, 1229, 1189, 859].map(|v: i32| v + (v - 1200).max(0));
    let before = game.clone();
    game.apply_root_action(&Action::FinalRace, &mut rng)?;
    assert!(game.next());
    game.run_stage(&RandomTrainer, &mut rng)?;
    assert_eq!(delta(&game, &before), [6, 6, 6, 12, 13, 52]);
    assert_eq!(game.uma().five_status, [1660, 1442, 1270, 1202, 872]);
    Ok(())
}

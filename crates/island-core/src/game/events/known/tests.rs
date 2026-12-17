//! 按实录核对单笔事件和相邻阶段。只在需要建设、行动结果时推进完整回合。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::{FriendOutState, Game, PersonType};
use umasim::search::FlatSearchGame;

use super::super::tests::known_turn;
use super::*;
use crate::game::replay::game_for_replay;
use crate::game::{Action, TuckerRepeat};

fn reach(game: &mut IslandGame, day: u8, stage: Stage, rng: &mut StdRng) -> Result<()> {
    while (game.day()?, game.stage) != (day, stage) {
        known_turn(game, rng)?;
        assert!(game.next());
    }
    Ok(())
}

fn begin_at(game: &mut IslandGame, day: u8) {
    game.base.turn = i32::from(day) - 1;
    game.stage = Stage::Begin;
    game.board_ready = false;
}

fn event(story: u32, source: EventSource, effects: EventEffects) -> KnownEvent {
    KnownEvent {
        story,
        source,
        choice: None,
        max_times: None,
        exclusive_group: None,
        effects,
    }
}

fn second_of_two() -> EventChoice {
    let two = NonZeroU8::new(2).unwrap();
    EventChoice { selected: two, total: two }
}

fn set_bond(game: &mut IslandGame, slot: usize, value: i32) {
    game.persons[slot].friendship = value;
    game.base.deck[slot].friendship = value;
}

#[test]
fn debut_and_new_year_rewards_follow_the_observed_phases() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(25);
    game.use_taiwan_training()?;
    game.base.uma.skill_pt = 0;
    game.settle_events(
        1,
        KnownEvents::Begin {
            fixed: Some(FixedEvent::Debut),
            events: vec![],
        },
    )?;
    // 501029100 已给 120，接下来的 400000400 没有第二笔技能 Pt。
    assert_eq!(game.uma().skill_pt, 120);
    assert!(game.next());

    reach(&mut game, 25, Stage::Begin, &mut rng)?;
    game.base.friend.out_state = FriendOutState::AfterUnlock;
    set_bond(&mut game, 5, 86);
    game.base.uma.five_status = [384, 382, 361, 317, 291];
    game.base.uma.skill_pt = 708;
    game.base.uma.vital = 79;
    game.base.uma.max_vital = 104;
    game.base.uma.motivation = 5;
    let new_year = FixedEvent::NewYear {
        choice: 2,
        effects: EventEffects {
            vital: 20,
            ..Default::default()
        },
    };
    let mut role_only = game.clone();
    role_only.apply_fixed(25, Some(new_year.clone()))?;
    assert_eq!((role_only.uma().vital, role_only.uma().five_status[0]), (99, 384));
    game.settle_events(
        25,
        KnownEvents::Begin {
            fixed: Some(new_year),
            events: vec![],
        },
    )?;
    assert_eq!(game.uma().five_status, [397, 382, 361, 317, 291]);
    assert_eq!(
        (game.uma().vital, game.uma().motivation, game.uma().skill_pt),
        (104, 5, 708)
    );
    assert_eq!((game.persons[5].friendship, game.base.deck[5].friendship), (91, 91));
    assert_eq!(game.hints().level(20324, 1), 3);
    assert!(game.next());

    reach(&mut game, 49, Stage::Begin, &mut rng)?;
    game.base.uma.skill_pt = 1733;
    game.base.uma.vital = 89;
    game.base.uma.max_vital = 112;
    game.settle_events(
        49,
        KnownEvents::Begin {
            fixed: Some(FixedEvent::NewYear {
                choice: 3,
                effects: EventEffects {
                    stats: [0, 0, 0, 0, 0, 35],
                    ..Default::default()
                },
            }),
            events: vec![],
        },
    )?;
    assert_eq!((game.uma().skill_pt, game.uma().vital), (1768, 89));
    assert!(game.next());

    // 训练后先结算塔克重复事件 809049032，再结算新年抽签 501029302。
    game.record_turn(49, 113, false)?;
    game.base.uma.five_status = [925, 776, 630, 739, 514];
    game.base.uma.vital = 72;
    game.base.uma.skill_pt = 1804;
    set_bond(&mut game, 5, 100);
    game.queue_tucker_training([5].into_iter())?;
    assert!(game.next());
    game.set_observed_tucker_repeat(49, TuckerRepeat::Capped)?;
    let ticket = EventEffects {
        vital: 20,
        ..Default::default()
    };
    game.settle_events(
        49,
        KnownEvents::End {
            outcome: None,
            events: vec![event(501029302, EventSource::Uma, ticket)],
        },
    )?;
    assert_eq!(game.uma().five_status, [925, 782, 630, 739, 514]);
    assert_eq!((game.uma().skill_pt, game.uma().vital), (1804, 92));
    Ok(())
}

#[test]
fn both_inheritances_update_raw_limits_existing_hints_and_aptitudes() -> Result<()> {
    let mut game = game_for_replay()?;
    begin_at(&mut game, 31);
    game.base.uma.five_status = [486, 439, 399, 452, 335];
    // 直接比较引擎原值。协议上限从 (1875,1713,1716,1600,1309) 开始。
    game.base.uma.five_status_limit = [2550, 2226, 2232, 2000, 1418];
    game.base.uma.skill_pt = 825;
    game.add_skill_hint(20001, 1, 1)?;
    let initial = game.uma().total_hints;
    let middle_s = Aptitudes {
        ground: [7, 7],
        distance: [4, 7, 8, 4],
        style: [5, 7, 2, 1],
    };
    game.apply_fixed(
        31,
        Some(FixedEvent::Inheritance {
            effects: EventEffects {
                stats: [32, 11, 13, 0, 13, 0],
                limits: [10, 12, 4, 0, 6],
                hints: vec![
                    (20001, 1, 3),
                    (20019, 1, 2),
                    (20111, 1, 3),
                    (20350, 1, 4),
                    (90062, 1, 2),
                ],
                ..Default::default()
            },
            aptitudes: Some(middle_s),
        }),
    )?;
    assert_eq!(game.uma().five_status, [518, 450, 412, 452, 348]);
    assert_eq!(game.uma().five_status_limit, [2560, 2238, 2236, 2000, 1424]);
    assert_eq!((game.uma().skill_pt, game.uma().total_hints - initial), (825, 14));
    assert_eq!(game.observed_aptitudes(), Some(middle_s));
    for (group, level) in [(20001, 4), (20019, 2), (20111, 3), (20350, 4), (90062, 2)] {
        assert_eq!(game.hints().level(group, 1), level, "T31 灵感 {group}");
    }

    begin_at(&mut game, 55);
    game.base.uma.five_status = [1024, 906, 715, 795, 552];
    game.base.uma.skill_pt = 1990;
    let before = game.uma().total_hints;
    let leader_s = Aptitudes {
        style: [5, 8, 2, 1],
        ..middle_s
    };
    game.apply_fixed(
        55,
        Some(FixedEvent::Inheritance {
            effects: EventEffects {
                stats: [17, 17, 10, 0, 10, 0],
                limits: [6, 6, 4, 0, 4],
                hints: vec![
                    (20019, 1, 1),
                    (20048, 1, 3),
                    (20072, 1, 5),
                    (20074, 1, 2),
                    (21036, 1, 2),
                ],
                ..Default::default()
            },
            aptitudes: Some(leader_s),
        }),
    )?;
    assert_eq!(game.uma().five_status, [1041, 923, 725, 795, 562]);
    assert_eq!(game.uma().five_status_limit, [2566, 2244, 2240, 2000, 1428]);
    assert_eq!((game.uma().skill_pt, game.uma().total_hints - before), (1990, 13));
    assert_eq!(game.observed_aptitudes(), Some(leader_s));
    for (group, level) in [(20019, 3), (20048, 3), (20072, 5), (20074, 2), (21036, 2)] {
        assert_eq!(game.hints().level(group, 1), level, "T55 灵感 {group}");
    }
    Ok(())
}

#[test]
fn card_30263_three_steps_include_the_second_choice_and_gold_hint() -> Result<()> {
    let mut game = game_for_replay()?;
    let chain = |step| EventSource::Chain {
        slot: 2,
        card: 30263,
        series: NonZeroU32::new(830263001).unwrap(),
        step: NonZeroU8::new(step).unwrap(),
    };

    begin_at(&mut game, 2);
    set_bond(&mut game, 2, 42);
    game.base.uma.five_status[2] = 135;
    let first = EventEffects {
        stats: [0, 0, 10, 0, 0, 0],
        bonds: vec![(2, 5)],
        ..Default::default()
    };
    game.apply_known_events(2, &[event(830263001, chain(1), first)])?;
    assert_eq!(game.uma().five_status[2], 145);
    assert_eq!((game.persons[2].friendship, game.base.deck[2].friendship), (47, 47));

    begin_at(&mut game, 16);
    set_bond(&mut game, 2, 100);
    game.base.uma.five_status = [251, 302, 276, 218, 170];
    game.base.uma.skill_pt = 367;
    game.base.uma.vital = 64;
    game.base.uma.motivation = 5;
    let role = EventEffects {
        stats: [5, 5, 5, 5, 5, 30],
        ..Default::default()
    };
    let second = EventEffects {
        vital: 10,
        ..Default::default()
    };
    let mut choice = event(830263002, chain(2), second);
    choice.choice = Some(second_of_two());
    game.apply_known_events(16, &[event(501029523, EventSource::Uma, role), choice])?;
    assert_eq!(game.uma().five_status, [256, 307, 281, 223, 175]);
    assert_eq!(
        (game.uma().vital, game.uma().skill_pt, game.uma().motivation),
        (74, 397, 5)
    );

    begin_at(&mut game, 41);
    // 此处为延期建设事件 400011108 已经发放后的力量。
    game.base.uma.five_status[2] = 496;
    let third = EventEffects {
        stats: [0, 0, 15, 0, 0, 0],
        hints: vec![(20211, 2, 1)],
        ..Default::default()
    };
    game.apply_known_events(41, &[event(830263003, chain(3), third)])?;
    assert_eq!(game.uma().five_status[2], 511);
    assert_eq!(game.hints().level(20211, 2), 1);
    assert_eq!((game.persons[2].friendship, game.base.deck[2].friendship), (100, 100));
    Ok(())
}

#[test]
fn t14_tucker_independent_choice_is_separate_from_unlock_and_repeat() -> Result<()> {
    for (region, bond, gain, after, power, vital) in [("JP", 85, 5, 90, 197, 88), ("TW", 93, 7, 100, 188, 79)] {
        let mut game = game_for_replay()?;
        if region == "TW" {
            game.use_taiwan_training()?;
        }
        begin_at(&mut game, 14);
        game.base.friend.out_state = FriendOutState::AfterUnlock;
        game.base.uma.max_vital = 104;
        game.base.uma.vital = vital;
        game.base.uma.five_status[2] = power;
        set_bond(&mut game, 5, bond);
        let effects = EventEffects {
            stats: [0, 0, 6, 0, 0, 0],
            vital: 16,
            bonds: vec![(5, gain)],
            ..Default::default()
        };
        let mut tucker = event(809049031, EventSource::Support { slot: 5, card: 30257 }, effects);
        tucker.choice = Some(second_of_two());
        let prior = game.tucker_report();
        game.apply_known_events(14, &[tucker])?;
        let expected = if region == "TW" { (194, 95) } else { (203, 104) };
        assert_eq!((game.uma().five_status[2], game.uma().vital), expected, "{region}");
        assert_eq!(
            (game.persons[5].friendship, game.base.deck[5].friendship),
            (after, after)
        );
        assert_eq!(game.base.friend.out_state, FriendOutState::AfterUnlock);
        assert_eq!(game.tucker_report(), prior);
    }
    Ok(())
}

#[test]
fn recorded_rest_and_declined_extra_training_use_distinct_recoveries() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(14);
    game.use_taiwan_training()?;
    for (day, before, after, max, mood) in [(5, 30, 80, 100, 4), (9, 40, 90, 104, 5)] {
        reach(&mut game, day, Stage::Train, &mut rng)?;
        game.base.uma.vital = before;
        game.base.uma.max_vital = max;
        game.base.uma.motivation = mood;
        game.apply_root_action(&Action::Rest, &mut rng)?;
        assert!(game.next());
        let recovery = EventEffects {
            vital: 50,
            ..Default::default()
        };
        game.settle_events(
            day,
            KnownEvents::End {
                outcome: Some(ActionOutcome::Rest { effects: recovery }),
                events: vec![],
            },
        )?;
        assert_eq!((game.uma().vital, game.uma().motivation), (after, mood), "T{day}");
        assert!(game.next());
    }

    // 台服完整局 T14 智力训练后体力 59。两服短局的塔克独立事件不在此局。
    reach(&mut game, 14, Stage::Train, &mut rng)?;
    game.reset_distribution();
    game.base.distribution[4] = vec![1, 2, 12];
    game.house = vec![0, 1, 2, 9, 11];
    game.base.uma.vital = 54;
    set_bond(&mut game, 1, 66);
    set_bond(&mut game, 2, 90);
    game.settle_training(&Action::Train(4), true, &mut rng)?;
    assert_eq!(game.uma().vital, 59);
    assert!(game.next());
    let effects = EventEffects { vital: 5, ..Default::default() };
    let mut extra = event(501029715, EventSource::ExtraTraining, effects);
    extra.choice = Some(second_of_two());
    game.settle_events(
        14,
        KnownEvents::End {
            outcome: None,
            events: vec![extra],
        },
    )?;
    assert_eq!(game.uma().vital, 64);
    Ok(())
}

#[test]
fn t67_mood_loss_uses_the_recorded_ten_point_vital_cost() -> Result<()> {
    let mut game = game_for_replay()?;
    begin_at(&mut game, 67);
    game.base.uma.vital = 69;
    game.base.uma.max_vital = 112;
    game.base.uma.motivation = 5;
    let loss = EventEffects {
        vital: -10,
        motivation: -1,
        ..Default::default()
    };
    game.apply_known_events(67, &[event(501029518, EventSource::MoodLoss, loss)])?;
    assert_eq!((game.uma().vital, game.uma().motivation), (59, 4));
    Ok(())
}

#[test]
fn unique_skill_upgrades_do_not_add_hint_levels() -> Result<()> {
    let mut game = game_for_replay()?;
    let initial = game.uma().total_hints;
    for (day, story, before, after) in [(51, 501029107, 1, 2), (55, 501029108, 2, 3), (72, 501029109, 3, 4)] {
        begin_at(&mut game, day);
        let source = EventSource::UniqueLevel {
            skill: NonZeroU32::new(110291).unwrap(),
            before: NonZeroU8::new(before).unwrap(),
            after: NonZeroU8::new(after).unwrap(),
        };
        game.apply_known_events(day, &[event(story, source, EventEffects::default())])?;
        assert_eq!(game.observed_unique(), Some((110291, after)));
        assert_eq!(game.uma().total_hints, initial);
    }
    Ok(())
}

#[test]
fn t78_reporter_and_role_complete_the_five_observed_payments() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut rng = StdRng::seed_from_u64(78);
    game.use_taiwan_training()?;
    reach(&mut game, 78, Stage::Train, &mut rng)?;
    assert_eq!(game.view().great_reviews, 5);
    game.base.friend.out_state = FriendOutState::AfterUnlock;
    game.base.friend.out_used.fill(true);
    let reporter = game.person_index_of_type(PersonType::Reporter).context("记者")?;
    game.persons[reporter].friendship = 18;
    game.base.uma.five_status = [1752, 1478, 1302, 1232, 892];
    game.base.uma.five_status_limit = [2566, 2244, 2240, 2000, 1428];
    game.base.uma.skill_pt = 3410;
    game.add_skill_hint(21036, 1, 2)?;
    game.apply_root_action(&Action::FinalRace, &mut rng)?;
    assert!(game.next());
    assert_eq!(game.uma().skill_pt, 3410);

    let press = EventEffects {
        stats: [0, 0, 0, 0, 0, 5],
        ..Default::default()
    };
    let ending = EventEffects {
        stats: [5, 5, 5, 5, 5, 20],
        ..Default::default()
    };
    game.settle_events(
        78,
        KnownEvents::End {
            outcome: game.fixture_outcome()?,
            events: vec![
                event(400000091, EventSource::Reporter, press),
                event(501029111, EventSource::Ending, ending),
            ],
        },
    )?;
    // 决赛、记者、剧本、塔克、角色分别给 104、5、540、65、20 技能 Pt。
    assert_eq!(game.uma().skill_pt, 4144);
    assert_eq!(game.uma().skill_pt - 3410, 734);
    assert_eq!(game.uma().five_status, [1840, 1566, 1372, 1320, 965]);
    assert_eq!(game.hints().level(21036, 1), 2);
    assert_eq!(game.hints().level(21036, 2), 1);
    assert!(!game.next());
    Ok(())
}

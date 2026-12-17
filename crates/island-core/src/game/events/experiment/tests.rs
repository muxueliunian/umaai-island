//! 只核对实验输入生成与实际结算，行动由测试指定。

use anyhow::{Result, bail};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::{Data, Ill};
use umasim::game::{FriendOutState, Game};
use umasim::search::FlatSearchGame;

use super::super::{ActionOutcome, EventProgress, EventSource};
use super::*;
use crate::game::replay::game_for_replay;
use crate::game::{Action, Stage};
use crate::testing;

fn scenario() -> Result<Experiment> {
    let path = testing::repo_root().join("tests/fixtures/experiment/tw102902.json");
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn start(config: Experiment) -> Result<IslandGame> {
    let dir = testing::data_dir();
    Data::init(&dir)?;
    config.start(
        &Config::load_from_data_root(&dir, None)?,
        IslandData::load(&dir)?.into(),
    )
}

fn at(game: &mut IslandGame, day: u8) {
    game.base.turn = i32::from(day) - 1;
    game.board_ready = false;
    game.stage = Stage::Begin;
    game.base.reset_rule_streams();
    game.reset_strategy_stream();
    game.event_progress.next_day();
}

fn pick(i: u8) -> Pick {
    Pick {
        option: NonZeroU8::new(i).unwrap(),
        result: None,
    }
}

#[test]
fn strict_default_and_trial_do_not_fill_in_each_others_records() -> Result<()> {
    let mut strict = game_for_replay()?;
    assert!(strict.experiment_input().is_none());
    assert!(strict.run_event_stage(1).is_err());
    let mut game = start(scenario()?)?;
    let before = game.clone();
    let explicit = KnownEvents::Begin {
        fixed: Some(FixedEvent::Debut),
        events: vec![],
    };
    assert!(game.settle_events(1, explicit.clone()).is_err());
    assert_eq!(game, before);
    game.run_event_stage(1)?;
    assert_eq!(game.experiment_input(), Some(&explicit));
    assert_eq!(game.uma().skill_pt, before.uma().skill_pt + 120);
    assert_eq!(game.view().fans, Some(1));
    let mut copy = game.clone();
    game.run_event_stage(1)?;
    assert_eq!(game, copy);
    for g in [&mut game, &mut copy] {
        assert!(g.next());
        assert!(g.set_fan_count(1, 9000).is_err());
        assert!(g.record_turn(1, 0, false).is_err());
        assert!(
            g.settle_training(&Action::Train(0), true, &mut StdRng::seed_from_u64(7))
                .is_err()
        );
        g.base.uma.vital = 10;
        g.apply_root_action(&Action::Rest, &mut StdRng::seed_from_u64(7))?;
        assert!(g.next());
        g.run_event_stage(1)?;
        assert!(matches!(g.uma().vital, 40 | 60 | 80));
        assert!(matches!(
            g.experiment_input(),
            Some(KnownEvents::End {
                outcome: Some(ActionOutcome::Rest { .. }),
                ..
            })
        ));
        let paid = g.clone();
        g.run_event_stage(1)?;
        assert_eq!(*g, paid);
    }
    assert_eq!(game, copy);
    Ok(())
}

#[test]
fn invalid_or_unresolved_settings_fail_without_fabricating_a_branch() -> Result<()> {
    let table = Catalog::get()?;
    for (story, option) in [
        (501029101, 4),
        (501029302, 1),
        (501029802, 1),
        (501029107, 1),
        (830062001, 1),
    ] {
        let mut input = scenario()?;
        input.choices.insert(story, pick(option));
        assert!(input.validate(table).is_err(), "剧情 {story}");
    }
    let mut input = scenario()?;
    input.choices.insert(
        501029516,
        Pick {
            option: NonZeroU8::new(2).unwrap(),
            result: NonZeroU8::new(2),
        },
    );
    assert!(input.validate(table).is_err());
    let mut input = scenario()?;
    input.choices.get_mut(&501029302).unwrap().result = NonZeroU8::new(3);
    assert!(input.validate(table).is_err());
    let mut input = scenario()?;
    input.inheritance[1].effects.hints.push((20002, 1, 2));
    assert!(input.validate(table).is_err());
    let mut input = scenario()?;
    input.inheritance[0].aptitudes = None;
    input.inheritance[0].effects = EventEffects::default();
    assert!(input.validate(table).is_err());
    assert!(serde_json::from_str::<Experiment>(r#"{"turns":[]}"#).is_err());
    Ok(())
}

#[test]
fn fixed_events_use_this_uma_and_apply_before_tucker() -> Result<()> {
    let mut game = start(scenario()?)?;
    at(&mut game, 25);
    game.base.friend.out_state = FriendOutState::AfterUnlock;
    game.base.uma.vital = 50;
    let before = game.base.uma.clone();
    game.run_event_stage(25)?;
    assert_eq!(game.uma().five_status[3] - before.five_status[3], 25);
    assert_eq!(game.uma().five_status[0] - before.five_status[0], 13);
    // 满破塔克的新年回复为 15 × 1.6，角色选一只增加根性。
    assert_eq!(game.uma().vital, 74);
    at(&mut game, 40);
    let guts = game.uma().five_status[3];
    game.run_event_stage(40)?;
    assert_eq!(game.uma().five_status[3], guts + 10);
    at(&mut game, 49);
    let pt = game.uma().skill_pt;
    game.run_event_stage(49)?;
    assert_eq!(game.uma().skill_pt, pt + 35);
    let story = Catalog::get()?.find(501029302)?;
    assert!(story.choose(Some(pick(1))).is_err());
    game.stage = Stage::End;
    game.base.uma.vital = 72;
    game.base.uma.max_vital = 112;
    game.base.uma.flags = Default::default();
    game.base.uma.motivation = 5;
    game.experiment_action(49, &mut StdRng::seed_from_u64(49))?;
    assert!(game.experiment_followups(49, &mut StdRng::seed_from_u64(49)).is_err());
    game.base.uma.flags.lucky_count = 1;
    game.base.uma.motivation = 4;
    assert!(game.experiment_followups(49, &mut StdRng::seed_from_u64(49)).is_err());
    game.base.uma.motivation = 5;
    game.experiment_followups(49, &mut StdRng::seed_from_u64(49))?;
    assert_eq!(game.uma().vital, 92);
    Ok(())
}

#[test]
fn inheritance_uses_two_independent_scenarios_and_existing_hint_ledger() -> Result<()> {
    let mut game = start(scenario()?)?;
    let old = game.uma().clone();
    at(&mut game, 31);
    game.run_event_stage(31)?;
    assert_eq!(game.uma().five_status[0], old.five_status[0] + 20);
    assert_eq!(game.uma().five_status_limit[0], old.five_status_limit[0] + 10);
    assert_eq!(game.hints().level(20002, 1), 1);
    assert_eq!(game.observed_aptitudes().unwrap().distance[1], 8);
    at(&mut game, 55);
    game.run_event_stage(55)?;
    assert_eq!(game.uma().five_status[2], old.five_status[2] + 15);
    assert_eq!(game.uma().five_status_limit[0], old.five_status_limit[0] + 15);
    assert_eq!(game.uma().skill_pt, old.skill_pt + 10);
    assert_eq!(game.hints().level(20002, 1), 3);
    assert_eq!(game.observed_aptitudes().unwrap().distance[1], 8);
    Ok(())
}

#[test]
fn candidate_set_includes_unknown_effects_and_separate_per_card_chains() -> Result<()> {
    let mut game = start(scenario()?)?;
    let table = Catalog::get()?;
    let available = |g: &IslandGame| -> Result<Vec<_>> {
        Ok(table
            .eligible(&g.event_progress, Kind::Chain)?
            .iter()
            .map(|s| s.story)
            .collect::<Vec<_>>())
    };
    assert_eq!(
        available(&game)?,
        [830019001, 830044001, 830062001, 830260001, 830263001]
    );
    assert_eq!(table.eligible(&game.event_progress, Kind::Support)?.len(), 10);
    assert_eq!(table.eligible(&game.event_progress, Kind::Guest)?.len(), 4);
    assert_eq!(table.eligible(&game.event_progress, Kind::MoodLoss)?.len(), 3);
    assert_eq!(table.eligible(&game.event_progress, Kind::Uma)?.len(), 11);
    let (_, effects) = table.find(830263001)?.choose(None)?;
    let b = game.persons[2].friendship;
    assert_eq!(effects.effects(game.uma(), &game.persons, Some(2))?.bonds, [(2, 5)]);
    for (day, id) in (2..).zip([830263001, 830263002, 830263003]) {
        at(&mut game, day);
        game.experiment_fixed(day)?;
        assert!(available(&game)?.contains(&id));
        let story = table.find(id)?;
        if day == 4 {
            assert!(story.event(game.uma(), &game.persons, None).is_err());
            game.persons[2].friendship = 100;
            game.base.deck[2].friendship = 100;
        }
        game.grant_story(day, story)?;
        if day == 2 {
            assert_eq!(game.persons[2].friendship, b + 5);
        }
        assert!(!available(&game)?.contains(&id));
        assert!(available(&game)?.contains(&830062001));
        assert!(!available(&game)?.contains(&830062002));
    }
    assert_eq!(game.hints().level(20211, 2), 1);
    Ok(())
}

#[test]
fn no_event_days_do_not_consume_a_draw_and_gaps_are_never_rerolled() -> Result<()> {
    let mut game = start(scenario()?)?;
    let table = Catalog::get()?;
    let weights = Data::get()?.consts.get_event_distribution();
    for (p, pct) in weights.into_iter().zip([35., 25., 10., 30.]) {
        assert!((p * 100.0 - pct).abs() < 1e-8);
    }
    let mut rng = StdRng::seed_from_u64(4);
    let before = rng.clone();
    for day in [1, 25, 31, 40, 49, 55, 61, 64, 72, 78] {
        assert!(table.draw(day, &EventProgress::default(), &mut rng)?.is_none());
    }
    assert_eq!(rng, before);
    at(&mut game, 2);
    // 直接用阶段自己的事件流定位首个无奖励候选，然后核对整个阶段拒绝提交。
    for seed in 1..=256 {
        game.set_rule_master(seed);
        let mut probe = game.clone();
        let mut stream = probe.base.take_rule_streams()?;
        if let Some(story) = table.draw(2, &game.event_progress, &mut stream.event)?
            && story.story == 830062001
        {
            let before = game.clone();
            let err = game.run_event_stage(2).unwrap_err();
            assert!(format!("{err:#}").contains("830062001"), "{err:#}");
            assert_eq!(game, before);
            assert!(!game.next());
            return Ok(());
        }
    }
    bail!("未命中目标缺口");
}

#[test]
fn extra_training_depends_only_on_todays_success_and_actual_axis() -> Result<()> {
    let mut game = start(scenario()?)?;
    assert!((action::extra_probability()? - 0.15).abs() < f64::EPSILON);
    game.base.set_last_train(0);
    for (day, action, axis) in [
        (36, Action::Train(4), Some(4)),
        (37, Action::Train(4), None),
        (40, Action::Train(0), None),
        (41, Action::IslandTrain, None),
        (61, Action::Train(2), None),
        (72, Action::Train(1), Some(1)),
        (73, Action::Train(1), None),
    ] {
        at(&mut game, day);
        game.note_training(&action)?;
        assert_eq!(game.ordinary_success(), axis);
    }
    at(&mut game, 72);
    game.note_training(&Action::Train(2))?;
    game.stage = Stage::End;
    game.base.uma.flags.ill.insert(Ill::FAT);
    game.base.uma.flags.aijiao = true;
    game.base.uma.vital = 71;
    let initial = game.clone();
    assert!(game.extra_training(2, pick(1)).is_err());
    let cure = Pick {
        result: NonZeroU8::new(2),
        ..pick(1)
    };
    let no_cure = Pick {
        result: NonZeroU8::new(1),
        ..pick(1)
    };
    assert!(game.extra_training(2, no_cure)?.effects.flags.is_none());
    let mut many = game.clone();
    many.base.uma.flags.ill.insert(Ill::SKIN);
    assert!(many.extra_training(2, cure).is_err());
    many.base.uma.flags.ill = Ill::UNKNOWN;
    assert!(many.extra_training(2, cure).is_err());
    many.base.uma.flags.ill = Ill::BAD_TRAINER;
    many.base.uma.flags.bad_trainer = true;
    let healing = many.extra_training(2, cure)?;
    many.apply_known_events(72, &[healing])?;
    assert!(many.uma().flags.ill.is_empty() && !many.uma().flags.bad_trainer);
    let accept = game.extra_training(2, cure)?;
    game.apply_known_events(72, &[accept])?;
    assert_eq!(game.uma().vital, 66);
    assert!(!game.uma().flags.ill.contains(Ill::FAT));
    assert_eq!(game.uma().five_status[2], initial.uma().five_status[2] + 5);
    assert_eq!(game.persons[6].friendship, initial.persons[6].friendship + 5);
    let mut game = initial;
    let decline = game.extra_training(2, pick(2))?;
    game.apply_known_events(72, &[decline])?;
    assert!(game.uma().flags.ill.contains(Ill::FAT));
    assert_eq!(game.uma().vital, 76);
    Ok(())
}

#[test]
fn shield_friendship_clamp_and_additional_injury_dimensions() -> Result<()> {
    let mut game = start(scenario()?)?;
    let table = Catalog::get()?;
    let mut low = game.clone();
    low.base.uma.motivation = 1;
    let capped = table.find(501029518)?.event(low.uma(), &low.persons, None)?;
    low.apply_known_events(1, &[capped])?;
    assert_eq!((low.uma().vital, low.uma().motivation), (90, 1));
    game.base.uma.flags.positive_thinking_count = 1;
    game.base.uma.flags.aijiao = true;
    game.persons[5].friendship = 96;
    game.base.deck[5].friendship = 96;
    let mood = table.find(501029518)?.event(game.uma(), &game.persons, None)?;
    assert_eq!(mood.source, EventSource::MoodLoss);
    assert_eq!(mood.effects.motivation, 0);
    game.apply_known_events(1, &[mood])?;
    assert_eq!(game.uma().flags.positive_thinking_count, 0);
    assert_eq!(game.uma().vital, 90);
    let friend = table.find(809049031)?.event(game.uma(), &game.persons, Some(pick(2)))?;
    assert_eq!(friend.effects.bonds, [(5, 4)]);
    game.apply_known_events(1, &[friend])?;
    assert_eq!(game.persons[5].friendship, 100);
    assert_eq!(game.uma().vital, 100);
    at(&mut game, 2);
    game.queue_training_failure(&Action::Train(0), 29)?;
    let mut rng = StdRng::seed_from_u64(22);
    assert!(game.experiment_action(2, &mut rng)?.0.is_none());
    at(&mut game, 3);
    game.queue_training_failure(&Action::Train(0), 30)?;
    let mut pairs = std::collections::BTreeSet::new();
    for _ in 0..256 {
        let Some(ActionOutcome::SevereInjury { extra: [a, b] }) = game.experiment_action(3, &mut rng)?.0 else {
            bail!("重伤缺少额外损失");
        };
        assert!(a < 5 && b < 5 && a != b);
        pairs.insert((a, b));
    }
    assert_eq!(pairs.len(), 20);
    Ok(())
}

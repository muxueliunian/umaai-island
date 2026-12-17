//! 已知输入必须能唯一结算。对照失败前的整个局面，包含规则流与已登记的塔克观测。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use super::*;
use crate::game::Action;
use crate::game::replay::game_for_replay;

fn debut(events: Vec<KnownEvent>) -> KnownEvents {
    KnownEvents::Begin {
        fixed: Some(FixedEvent::Debut),
        events,
    }
}

fn end(outcome: Option<ActionOutcome>) -> KnownEvents {
    KnownEvents::End { outcome, events: vec![] }
}

fn story(id: u32) -> KnownEvent {
    KnownEvent {
        story: id,
        source: EventSource::Uma,
        choice: None,
        max_times: NonZeroU8::new(1),
        exclusive_group: None,
        effects: EventEffects {
            stats: [0, 0, 0, 0, 0, 7],
            ..Default::default()
        },
    }
}

fn refuse(game: &mut IslandGame, records: KnownEvents, reason: &str) -> Result<()> {
    let before = game.clone();
    let error = game.settle_events(game.day()?, records).unwrap_err();
    assert!(error.to_string().contains(reason), "{error:#}");
    assert_eq!(*game, before);
    Ok(())
}

#[test]
fn missing_phase_is_distinct_from_empty_and_cannot_be_skipped() -> Result<()> {
    let mut game = game_for_replay()?;
    let before = game.clone();
    assert!(game.run_event_stage(1).unwrap_err().to_string().contains("Begin"));
    assert!(!game.next());
    assert_eq!(game, before);
    assert!(game.settle_events(2, debut(vec![])).is_err());
    refuse(&mut game, end(None), "阶段")?;
    refuse(&mut game, KnownEvents::Begin { fixed: None, events: vec![] }, "登场")?;
    game.settle_events(1, debut(vec![]))?;
    refuse(&mut game, debut(vec![]), "已结算")?;
    assert!(game.next());
    game.record_turn(1, 0, false)?;
    assert!(game.next());
    let after_action = game.clone();
    assert!(game.run_event_stage(1).unwrap_err().to_string().contains("End"));
    assert!(!game.next());
    assert_eq!(game, after_action);
    game.settle_events(1, end(None))?;
    assert!(game.next());
    Ok(())
}

#[test]
fn repeated_story_exclusivity_limits_and_late_errors_do_not_leak_rewards() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut one = story(501029523);
    let mut two = story(501029500);
    one.exclusive_group = NonZeroU32::new(42);
    two.exclusive_group = NonZeroU32::new(42);
    refuse(&mut game, debut(vec![one.clone(), one.clone()]), "重复")?;
    refuse(&mut game, debut(vec![one.clone(), two.clone()]), "互斥")?;
    two.exclusive_group = None;
    two.effects.stats[5] = i32::MAX;
    refuse(&mut game, debut(vec![one.clone(), two]), "溢出")?;
    let start = game.uma().skill_pt;
    game.settle_events(1, debut(vec![one.clone()]))?;
    assert_eq!(game.uma().skill_pt, start + 127);
    assert!(game.next());
    game.record_turn(1, 0, false)?;
    assert!(game.next());
    game.settle_events(1, end(None))?;
    assert!(game.next());
    for (limit, reason) in [(Some(1), "达到次数上限"), (None, "改变次数上限")] {
        one.max_times = limit.and_then(NonZeroU8::new);
        let records = KnownEvents::Begin {
            fixed: None,
            events: vec![one.clone()],
        };
        refuse(&mut game, records, reason)?;
    }
    game.settle_events(2, KnownEvents::Begin { fixed: None, events: vec![] })?;
    assert_eq!(game.uma().skill_pt, start + 127);
    Ok(())
}

#[test]
fn guest_support_has_no_deck_slot_and_chains_cannot_skip_a_step() -> Result<()> {
    let mut game = game_for_replay()?;
    let mut chain = story(830263002);
    let two = NonZeroU8::new(2).unwrap();
    chain.choice = Some(EventChoice { selected: two, total: two });
    chain.source = EventSource::Chain {
        slot: 2,
        card: 30263,
        series: NonZeroU32::new(830263001).unwrap(),
        step: NonZeroU8::new(2).unwrap(),
    };
    refuse(&mut game, debut(vec![chain.clone()]), "跳段")?;
    chain.source = EventSource::Support { slot: 1, card: 30263 };
    refuse(&mut game, debut(vec![chain]), "卡号")?;
    let mut independent = story(809049031);
    independent.source = EventSource::Support { slot: 5, card: 30257 };
    refuse(&mut game, debut(vec![independent]), "实际卡槽")?;
    let mut guest = story(830230001);
    guest.source = EventSource::Guest { card: 30230 };
    guest.effects.bonds.push((0, 1));
    refuse(&mut game, debut(vec![guest.clone()]), "卡组外")?;
    guest.effects.bonds.clear();
    refuse(&mut game, debut(vec![guest.clone()]), "实际选择")?;
    guest.choice = Some(EventChoice { selected: two, total: two });
    game.settle_events(1, debut(vec![guest]))?;
    Ok(())
}

#[test]
fn rest_outing_and_severe_injury_wait_for_their_own_result() -> Result<()> {
    let mut root = game_for_replay()?;
    root.settle_events(1, debut(vec![]))?;
    assert!(root.next());
    let mut rng = StdRng::seed_from_u64(310);
    for (action, reason) in [(Action::Rest, "休息"), (Action::Outing, "外出")] {
        let mut game = root.clone();
        game.uma_mut().vital = 10;
        game.apply_root_action(&action, &mut rng)?;
        assert!(game.next());
        refuse(&mut game, end(None), reason)?;
        let effects = EventEffects {
            vital: 50,
            ..Default::default()
        };
        let rest = ActionOutcome::Rest { effects: effects.clone() };
        let outing = ActionOutcome::Outing { effects };
        let (correct, wrong) = if action == Action::Rest {
            (rest, outing)
        } else {
            (outing, rest)
        };
        refuse(&mut game, end(Some(wrong)), reason)?;
        game.settle_events(1, end(Some(correct)))?;
        assert_eq!(game.uma().vital, 60);
    }
    root.reset_distribution();
    root.uma_mut().vital = 34;
    let train = Action::Train(0);
    assert_eq!(root.training_preview(&train)?.failure_rate, 30);
    root.settle_training(&train, false, &mut rng)?;
    assert!(root.next());
    refuse(&mut root, end(None), "重伤")?;
    for extra in [[2, 2], [0, 5]] {
        refuse(&mut root, end(Some(ActionOutcome::SevereInjury { extra })), "重伤")?;
    }
    let before = root.uma().five_status;
    root.settle_events(1, end(Some(ActionOutcome::SevereInjury { extra: [1, 2] })))?;
    for (i, amount) in [10, 10, 10, 0, 0].into_iter().enumerate() {
        assert_eq!(root.uma().five_status[i], before[i] - amount);
    }
    Ok(())
}

#[test]
fn phase_exclusivity_spans_reporter_and_ending_and_dedicated_rewards_cannot_be_reentered() -> Result<()> {
    let mut reporter = story(400000091);
    reporter.source = EventSource::Reporter;
    reporter.exclusive_group = NonZeroU32::new(3);
    let mut role = story(501029111);
    role.source = EventSource::Ending;
    role.exclusive_group = reporter.exclusive_group;
    let records = KnownEvents::End {
        outcome: None,
        events: vec![reporter, role],
    };
    assert!(records.check_groups().unwrap_err().to_string().contains("互斥"));
    let mut game = game_for_replay()?;
    for id in [
        400000001, 801000003, 400000106, 501029718, 501029303, 809049032, 400011027, 400000035, 501009713,
    ] {
        refuse(&mut game, debut(vec![story(id)]), "专门")?;
    }
    let mut role = story(501029523);
    role.source = EventSource::Support { slot: 0, card: 30260 };
    refuse(&mut game, debut(vec![role]), "冒用")?;
    let mut forged = story(801002001);
    forged.source = EventSource::Support { slot: 0, card: 30260 };
    refuse(&mut game, debut(vec![forged]), "来源卡")?;
    let mut last = story(830263003);
    last.source = EventSource::Support { slot: 2, card: 30263 };
    refuse(&mut game, debut(vec![last]), "连续剧情")?;
    Ok(())
}

#[test]
fn tagged_events_cannot_hide_extra_fields_or_empty_inheritance() -> Result<()> {
    let record = r#"{"phase":"begin","fixed":{"kind":"debut","effects":{}},"events":[]}"#;
    assert!(serde_json::from_str::<KnownEvents>(record).is_err());
    assert!(serde_json::from_str::<EventSource>(r#"{"kind":"uma","slot":2}"#).is_err());
    assert!(serde_json::from_str::<EventSource>(r#"{"kind":"uma"}"#).is_ok());
    let mut game = game_for_replay()?;
    let fixed = FixedEvent::Inheritance {
        effects: EventEffects::default(),
        aptitudes: None,
    };
    assert!(game.apply_fixed(31, Some(fixed)).is_err());
    Ok(())
}

#[test]
fn training_staff_rewards_use_the_right_participant_and_require_a_training() -> Result<()> {
    use umasim::game::PersonType;
    let mut game = game_for_replay()?;
    let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
    let mut staff = story(400000009);
    staff.source = EventSource::Staff;
    staff.effects.stats[5] = 2;
    staff.effects.bonds = vec![(chair, 5)];
    refuse(&mut game, debut(vec![staff.clone()]), "成功训练")?;
    game.settle_events(1, debut(vec![]))?;
    assert!(game.next());
    game.reset_distribution();
    game.settle_training(&Action::Train(0), true, &mut StdRng::seed_from_u64(123))?;
    assert!(game.next());
    let before = game.clone();
    let records = |event| KnownEvents::End {
        events: vec![event],
        outcome: None,
    };
    let mut wrong = staff.clone();
    wrong.effects.bonds = vec![(0, 5)];
    refuse(&mut game, records(wrong), "牵绊归属")?;
    game.settle_events(1, records(staff))?;
    assert_eq!(game.uma().skill_pt, before.uma().skill_pt + 2);
    assert_eq!(game.persons[chair].friendship, before.persons[chair].friendship + 5);
    Ok(())
}

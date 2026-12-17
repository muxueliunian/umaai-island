use serde_json::json;
use umasim::game::{BasePerson, Game};

use super::*;
use crate::game::replay::game_for_replay;

#[test]
fn raw_limits_apply_before_gains_and_losses_keep_raw_units() -> Result<()> {
    let mut game = game_for_replay()?;
    let uma = &mut game.base.uma;
    uma.five_status = [1199, 1200, 1304, 80, 1302];
    uma.five_status_limit = [1200, 1300, 1500, 90, 1400];
    uma.skill_pt = 17;
    uma.max_vital = 100;
    uma.vital = 99;
    game.apply_effects(&EventEffects {
        stats: [8, 1, -3, 18, -3, 7],
        limits: [5, 0, 0, 0, -101],
        vital: 12,
        max_vital: 4,
        ..Default::default()
    })?;
    let uma = &game.base.uma;
    assert_eq!(uma.five_status_limit, [1205, 1300, 1500, 90, 1299]);
    assert_eq!(uma.five_status, [1205, 1202, 1301, 90, 1299]);
    assert_eq!((uma.skill_pt, uma.vital, uma.max_vital), (24, 104, 104));

    game.apply_effects(&EventEffects {
        stats: [0, 0, 0, 0, 0, -24],
        vital: -8,
        ..Default::default()
    })?;
    assert_eq!((game.base.uma.skill_pt, game.base.uma.vital), (0, 96));
    Ok(())
}

#[test]
fn actual_motivation_and_explicit_shield_consumption_are_independent() -> Result<()> {
    let mut game = game_for_replay()?;
    game.base.uma.motivation = 4;
    game.base.uma.flags = UmaFlags {
        aijiao: true,
        positive_thinking_count: 2,
        ..Default::default()
    };
    let mut expected = game.base.uma.flags.clone();
    game.apply_effects(&EventEffects {
        motivation: -1,
        ..Default::default()
    })?;
    assert_eq!(game.base.uma.motivation, 3);
    assert_eq!(game.base.uma.flags, expected);

    expected.positive_thinking_count = 1;
    expected.ill = Ill::HEADACHE;
    let event = EventEffects {
        flags: Some(expected.clone()),
        ..Default::default()
    };
    let wire = serde_json::to_value(&event)?;
    let decoded: EventEffects = serde_json::from_value(wire)?;
    assert_eq!(decoded, event);
    game.apply_effects(&decoded)?;
    assert_eq!(game.base.uma.motivation, 3);
    assert_eq!(game.base.uma.flags, expected);
    Ok(())
}

#[test]
fn omitted_flags_preserve_state_and_incomplete_snapshots_fail() -> Result<()> {
    let mut game = game_for_replay()?;
    game.base.uma.flags.ill = Ill::SKIN;
    let mut input = serde_json::to_value(EventEffects::default())?;
    input.as_object_mut().context("事件对象")?.remove("flags");
    game.apply_effects(&serde_json::from_value::<EventEffects>(input.clone())?)?;
    assert_eq!(game.base.uma.flags.ill, Ill::SKIN);
    input["flags"] = json!({ "positive_thinking_count": 1 });
    assert!(serde_json::from_value::<EventEffects>(input.clone()).is_err());
    input["flags"] = serde_json::to_value(UmaFlags::default())?;
    input["flags"]["other"] = json!(true);
    assert!(serde_json::from_value::<EventEffects>(input.clone()).is_err());
    input["flags"] = json!(null);
    input["other"] = json!(1);
    assert!(serde_json::from_value::<EventEffects>(input).is_err());
    Ok(())
}

#[test]
fn support_and_staff_receive_net_bonds_once_even_with_charm() -> Result<()> {
    let mut game = game_for_replay()?;
    game.base.uma.flags.aijiao = true;
    let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
    let reporter = game.person_index_of_type(PersonType::Reporter).context("记者")?;
    let tucker = game.person_index_of_card(30257).context("塔克")?;
    for slot in [0, tucker] {
        game.persons[slot].friendship = 95;
        game.base.deck[slot].friendship = 95;
    }
    game.apply_effects(&EventEffects {
        bonds: vec![(0, 4), (tucker, -3), (chair, 7), (reporter, 1)],
        ..Default::default()
    })?;
    for (slot, expected) in [(0, 99), (tucker, 92)] {
        assert_eq!(game.persons[slot].friendship, expected);
        assert_eq!(game.base.deck[slot].friendship, expected);
    }
    assert_eq!(
        (game.persons[chair].friendship, game.persons[reporter].friendship),
        (7, 1)
    );
    Ok(())
}

#[test]
fn bonds_reject_duplicate_missing_pj_and_inconsistent_slots() -> Result<()> {
    let mut game = game_for_replay()?;
    let pj = game.persons.len();
    game.add_person(BasePerson {
        person_type: PersonType::Npc,
        ..Default::default()
    });
    for bonds in [
        vec![(0, 0), (0, 0)],
        vec![(pj, 1)],
        vec![(pj + 1, 1)],
        vec![(0, 101)],
        vec![(0, -101)],
    ] {
        let event = EventEffects { bonds, ..Default::default() };
        assert!(game.clone().apply_effects(&event).is_err(), "{event:?}");
    }
    let event = EventEffects {
        bonds: vec![(0, 1)],
        ..Default::default()
    };
    let mut wrong_type = game.clone();
    wrong_type.persons[0].person_type = PersonType::Npc;
    assert!(wrong_type.apply_effects(&event).is_err());
    game.base.deck[0].friendship += 1;
    assert!(game.apply_effects(&event).is_err());
    Ok(())
}

#[test]
fn hint_score_counts_only_new_levels_per_group_and_rarity() -> Result<()> {
    let mut game = game_for_replay()?;
    game.add_skill_hint(20135, 1, 4)?;
    let before = game.base.uma.total_hints;
    game.apply_effects(&EventEffects {
        hints: vec![(20135, 1, 3), (20135, 2, 2)],
        ..Default::default()
    })?;
    assert_eq!(game.hints.iter().collect::<Vec<_>>(), [(20135, 1, 5), (20135, 2, 2)]);
    assert_eq!(game.base.uma.total_hints, before + 3);
    for hints in [
        vec![(20135, 1, 2), (20135, 1, 1)],
        vec![(0, 1, 1)],
        vec![(20135, 0, 1)],
        vec![(20135, 1, 0)],
        vec![(20135, 1, 6)],
    ] {
        let event = EventEffects { hints, ..Default::default() };
        assert!(game.clone().apply_effects(&event).is_err(), "{event:?}");
    }
    Ok(())
}

#[test]
fn invalid_counts_conflicting_flags_and_out_of_range_deltas_fail() -> Result<()> {
    let mut game = game_for_replay()?;
    game.base.uma.five_status[0] = 1;
    game.base.uma.skill_pt = 1;
    game.base.uma.vital = 1;
    let mut input = serde_json::to_value(EventEffects {
        flags: Some(UmaFlags::default()),
        ..Default::default()
    })?;
    for (field, value) in [
        ("positive_thinking_count", -1),
        ("lucky_count", -1),
        ("refresh_mind", -1),
        ("ill", i32::from(Ill::ANY.bits())),
        ("ill", i32::from(Ill::BAD_TRAINER.bits())),
    ] {
        let mut invalid = input.clone();
        invalid["flags"][field] = json!(value);
        let event: EventEffects = serde_json::from_value(invalid)?;
        assert!(game.clone().apply_effects(&event).is_err(), "{field}");
    }
    input["flags"]["qiezhe"] = json!(true);
    input["flags"]["xiaoqie"] = json!(true);
    let event: EventEffects = serde_json::from_value(input)?;
    assert!(game.clone().apply_effects(&event).is_err());

    for (field, delta) in [
        ("stats", json!([i32::MAX, 0, 0, 0, 0, 0])),
        ("stats", json!([i32::MIN, 0, 0, 0, 0, 0])),
        ("stats", json!([0, 0, 0, 0, 0, i32::MAX])),
        ("stats", json!([0, 0, 0, 0, 0, -2])),
        ("limits", json!([0, 0, 0, 0, i32::MAX])),
        ("limits", json!([0, 0, 0, 0, i32::MIN])),
        ("max_vital", json!(i32::MAX)),
        ("max_vital", json!(i32::MIN)),
        ("vital", json!(i32::MAX)),
        ("motivation", json!(-5)),
        ("motivation", json!(5)),
    ] {
        let mut invalid = serde_json::to_value(EventEffects::default())?;
        invalid[field] = delta;
        let event: EventEffects = serde_json::from_value(invalid)?;
        assert!(game.clone().apply_effects(&event).is_err(), "{event:?}");
    }
    Ok(())
}

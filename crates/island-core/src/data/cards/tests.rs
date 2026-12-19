use std::collections::BTreeSet;

use umaai_core::gamedata::SupportCardData;

use super::*;
use crate::testing;

#[test]
fn all_full_levels_match_card_db_and_taiwan_locks_only_its_unique() -> Result<()> {
    let bytes = std::fs::read(testing::data_dir().join("cardDB.json"))?;
    let source: BTreeMap<u32, SupportCardData> = serde_json::from_slice(&bytes)?;
    let jp = catalog(false)?;
    let tw = catalog(true)?;
    assert_eq!((source.len(), jp.len(), tw.len()), (563, 563, 489));
    let mut differences = BTreeSet::new();
    let mut changed = 0;
    for (id, card) in source {
        assert_eq!(card.card_value.len(), 5);
        for (rank, row) in card.card_value.iter().enumerate() {
            let rank = u32::try_from(rank)?;
            let mut full = resolve(id, rank, None, false)?;
            assert_eq!(u32::from(full.level), 15 + 5 * (card.rarity + rank));
            assert!(full.unlocked);
            let panel = full.regular.add(&full.permanent);
            assert_eq!(panel.bonus, row.bonus, "{id}/{rank}");
            assert_eq!(panel.ganjing, row.ganjing, "{id}/{rank}");
            assert_eq!(panel.xunlian, row.xunlian, "{id}/{rank}");
            assert_eq!(panel.saihou, row.saihou, "{id}/{rank}");
            assert_eq!(panel.wiz_vital_bonus, row.wiz_vital_bonus, "{id}/{rank}");
            for (actual, expected) in [
                (panel.youqing, row.youqing),
                (panel.fail_rate_drop, row.fail_rate_drop),
                (panel.vital_cost_drop, row.vital_cost_drop),
            ] {
                assert!((actual - expected).abs() < 1e-5, "{id}/{rank} {actual} 与 {expected}");
            }
            let Some((_, unlock)) = tw.get(&id) else {
                assert!(resolve(id, rank, None, true).is_err());
                continue;
            };
            let local = resolve(id, rank, None, true)?;
            if matches!(id, 10128 | 30257) {
                // 日服保留引擎友人倍率，台服逐级取值在五档上限处与卡表相符。
                assert_eq!(full.regular.event_effect_up, 0);
                assert_eq!(full.regular.event_recovery_amount_up, 0);
                full.regular.event_effect_up = row.event_effect_up;
                full.regular.event_recovery_amount_up = row.event_recovery_amount_up;
            }
            assert_eq!(local.regular, full.regular);
            assert_eq!(local.fan_bonus, full.fan_bonus);
            assert_eq!(local.unlocked, local.level >= *unlock);
            if local.unlocked {
                assert_eq!(local, full);
            } else {
                assert_eq!(local.permanent, CardTrainingEffect::default());
                if full.permanent != local.permanent {
                    differences.insert(id);
                    changed += 1;
                }
            }
        }
    }
    assert_eq!((differences.len(), changed), (23, 46));
    Ok(())
}

#[test]
fn taiwan_tucker_event_bonuses_follow_actual_levels() -> Result<()> {
    for (id, level, recovery, effect) in [
        (10128, 4, 0, 0),
        (10128, 5, 10, 5),
        (10128, 28, 25, 12),
        (10128, 40, 30, 15),
        (30257, 1, 10, 0),
        (30257, 10, 19, 10),
        (30257, 30, 40, 20),
        (30257, 37, 47, 23),
        (30257, 50, 60, 30),
    ] {
        let regular = resolve(id, 4, Some(level), true)?.regular;
        assert_eq!(regular.event_recovery_amount_up, recovery);
        assert_eq!(regular.event_effect_up, effect);
    }
    Ok(())
}

#[test]
fn actual_levels_use_lv1_interpolation_and_local_unlocks() -> Result<()> {
    let low = resolve(20073, 0, Some(15), true)?;
    assert_eq!(low.regular.youqing, 13.0);
    assert_eq!(low.regular.ganjing, 27);
    assert_eq!(low.fan_bonus, 3);
    assert!(!low.unlocked);
    assert_eq!(low.permanent, CardTrainingEffect::default());
    assert_eq!(resolve(20073, 0, Some(15), false)?.permanent.xunlian, 5);
    assert!(!resolve(20073, 0, Some(24), true)?.unlocked);
    assert_eq!(resolve(20073, 0, Some(25), true)?.permanent.bonus[2], 1);
    assert_eq!(resolve(10003, 0, Some(18), true)?.regular.ganjing, 23);
    let wisdom = resolve(10049, 0, Some(18), true)?.regular;
    assert_eq!((wisdom.ganjing, wisdom.wiz_vital_bonus), (23, 1));
    assert_eq!(
        resolve(10027, 0, Some(18), true)?.regular,
        resolve(10027, 0, None, true)?.regular
    );
    // 30137 为动态固有，等级门槛与常驻固有一致地按服别生效。
    assert!(!resolve(30137, 0, Some(29), true)?.unlocked);
    assert!(resolve(30137, 0, Some(30), true)?.unlocked);
    assert!(resolve(30137, 0, Some(1), false)?.unlocked);
    Ok(())
}

#[test]
fn supplemental_anchors_do_not_depend_on_limit_break() -> Result<()> {
    for id in [30282, 30293, 30300] {
        for (level, expected) in [(1, 1), (29, 6), (30, 7), (35, 8), (40, 9), (45, 10), (50, 20)] {
            let reference = resolve(id, 4, Some(level), false)?;
            assert_eq!(reference.regular.xunlian, expected);
            for rank in 0..=4 {
                if 30 + rank * 5 >= u32::from(level) {
                    assert_eq!(resolve(id, rank, Some(level), false)?, reference);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn first_and_last_anchors_and_fan_unique() -> Result<()> {
    let values = [-1, -1, 1, -1, -1, 5, -1, -1, -1, -1, -1];
    assert_eq!(interpolate(&values, 9), 0);
    assert_eq!(interpolate(&values, 10), 1);
    assert_eq!(interpolate(&values, 24), 4);
    assert_eq!(interpolate(&values, 50), 5);
    let card = Card {
        id: 30001,
        rarity: 3,
        regular: vec![(16, values)],
        permanent: vec![(16, 10)],
    };
    card.validate(30)?;
    assert_eq!(card.effects(29, 30).fan_bonus, 5);
    assert_eq!(card.effects(30, 30).fan_bonus, 15);
    Ok(())
}

#[test]
fn unknown_cards_invalid_slots_and_malformed_curves_fail() -> Result<()> {
    assert!(resolve(30282, 4, None, true).is_err());
    assert!(resolve(20073, 5, None, false).is_err());
    assert!(resolve(20073, 0, Some(0), false).is_err());
    assert!(resolve(20073, 0, Some(26), false).is_err());
    let mut card = catalog(false)?[&20073].0.clone();
    assert!(card.validate(0).is_err());
    assert!(card.validate(46).is_err());
    card.regular[0].1[0] = -2;
    assert!(card.validate(1).is_err());
    card.regular[0].1[0] = 5;
    card.regular.push((99, [1; 11]));
    assert!(card.validate(1).is_err());
    Ok(())
}

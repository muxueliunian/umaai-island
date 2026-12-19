use anyhow::{Context, Result};
use rand::SeedableRng;
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use serde::Deserialize;
use umasim::game::SupportCard;

use super::{HintChoices, HintReward, IslandGame};
use crate::game::test_game;
use crate::testing;

// 801000003 前后的相邻有效响应。partner 是实录一基卡槽，hint_group 由该卡与奖励反查。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    day: u8,
    partner: usize,
    hint_group: u32,
    status: [i32; 5],
    gain: [i32; 6],
    // 技能组、稀有度、事件前等级、事件后等级。
    skill: Option<(u32, u8, u8, u8)>,
}

#[test]
fn replay_dec17_training_hint_rewards_without_bond_changes() -> Result<()> {
    let file = testing::repo_root().join("tests/fixtures/hints/dec17.json");
    let records: Vec<Receipt> = serde_json::from_slice(&std::fs::read(file)?)?;
    let mut initial = test_game()?;
    initial.use_taiwan_training()?;
    let mut counts = [0; 2];
    for row in records {
        let mut game = initial.clone();
        let day = row.day;
        let raw = |display: i32| display + (display - 1200).max(0);
        game.base.uma.five_status = row.status.map(raw);
        let mut expected = Vec::new();
        if let Some((group, rarity, before, after)) = row.skill {
            game.add_skill_hint(group, rarity, before)?;
            expected.push((group, rarity, after));
            counts[0] += 1;
        } else {
            counts[1] += 1;
        }
        let previous_total = game.base.uma.total_hints;
        game.award_hint_group(row.partner - 1, row.hint_group)?;
        let increment = row.skill.map_or(0, |(_, _, before, after)| i32::from(after - before));
        assert_eq!(game.base.uma.total_hints - previous_total, increment, "T{day} 计分增量");
        assert_eq!(game.hints.iter().collect::<Vec<_>>(), expected, "T{day} 灵感");
        let mut status = row.status;
        for (value, gain) in status.iter_mut().zip(row.gain) {
            *value += gain;
        }
        assert_eq!(game.base.uma.five_status, status.map(raw), "T{day} 五维");
        assert_eq!(
            game.base.uma.skill_pt - initial.base.uma.skill_pt,
            row.gain[5],
            "T{day} 技能 Pt"
        );
        assert_eq!(game.persons, initial.persons, "T{day} 人头");
        assert_eq!(game.base.deck, initial.base.deck, "T{day} 卡组");
    }
    assert_eq!(counts, [17, 8]);
    Ok(())
}

#[test]
fn different_sources_share_the_same_skill_cap_but_not_other_rarities() -> Result<()> {
    let mut game = test_game()?;
    let mut expected = game.base.uma.clone();
    assert_eq!(game.hints.level(20135, 1), 0);
    game.add_skill_hint(20135, 2, 3)?;
    game.award_hint_group(0, 4)?;
    game.award_hint_group(4, 8)?;
    assert_eq!(game.hints.level(20135, 1), 3);
    assert_eq!(game.base.uma.total_hints, expected.total_hints + 6);
    assert_eq!(game.hints.gain(20135, 1, u8::MAX), 2);
    game.add_skill_hint(20135, 1, u8::MAX)?;
    assert_eq!(game.hints.gain(20135, 1, 3), 0);
    assert_eq!(game.hints.gain(20135, 2, 3), 2);
    game.award_hint_group(0, 4)?;
    assert_eq!(game.hints.iter().collect::<Vec<_>>(), [(20135, 1, 5), (20135, 2, 3)]);
    expected.total_hints += 8;
    assert_eq!(game.base.uma, expected);
    Ok(())
}

#[test]
fn capped_skills_leave_only_the_complete_stat_group() -> Result<()> {
    let mut game = test_game()?;
    for group in [20050, 20076, 20118, 20135, 20153, 20237, 20276] {
        game.add_skill_hint(group, 1, 5)?;
    }
    let mut expected = game.clone();
    expected.base.uma.five_status[0] += 6;
    expected.base.uma.five_status[2] += 2;
    game.award_hint(0, &mut StdRng::seed_from_u64(413))?;
    assert_eq!(game, expected);
    Ok(())
}

#[test]
fn japanese_card_30289_keeps_its_skill_and_wisdom_rewards_separate() -> Result<()> {
    let mut game = test_game()?;
    game.base.deck[0] = SupportCard::new(302894)?;
    let mut start = game.base.uma.clone();
    // 日服首期大好评，skill_data.id=202952。
    game.award_hint_group(0, 8)?;
    assert_eq!(game.hints.level(20295, 1), 3);
    start.total_hints += 3;
    assert_eq!(game.base.uma, start);
    game.award_hint_group(0, 14)?;
    assert_eq!(game.base.uma.five_status[4], start.five_status[4] + 6);
    assert_eq!(game.base.uma.skill_pt, start.skill_pt + 5);
    assert_eq!(game.base.uma.total_hints, start.total_hints);
    let before = game.clone();
    assert!(game.use_taiwan_training().is_err());
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn support_hint_selects_only_cards_with_a_regional_pool_and_never_adds_bonds() -> Result<()> {
    let mut game = test_game()?;
    game.use_taiwan_training()?;
    // 只留槽 4 的台服根性卡。该卡仅有一组属性，友人和日服独有卡不能分到这次奖励。
    for (slot, card) in [(0, 302714), (1, 302724), (2, 302734), (4, 302744)] {
        game.base.deck[slot] = SupportCard::new(card)?;
    }
    let mut expected = game.clone();
    expected.award_hint_group(3, 1)?;
    let mut rng = StdRng::seed_from_u64(147);
    game.award_support_hint(&mut rng)?;
    assert_eq!(game, expected);
    game.base.deck[3] = SupportCard::new(302894)?;
    let before = game.clone();
    game.award_support_hint(&mut rng)?;
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn overflowing_score_leaves_the_ledger_unchanged() -> Result<()> {
    let mut game = test_game()?;
    game.add_skill_hint(20135, 1, 4)?;
    game.base.uma.total_hints = i32::MAX;
    let before = game.clone();
    assert!(game.add_skill_hint(20135, 1, 2).is_err());
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn friend_and_invalid_requests_do_not_change_the_game() -> Result<()> {
    let mut game = test_game()?;
    let before = game.clone();
    let mut rng = StdRng::seed_from_u64(87);
    game.award_hint(5, &mut rng)?;
    assert!(game.award_hint(6, &mut rng).is_err());
    assert!(game.award_hint_group(0, 0).is_err());
    assert!(game.add_skill_hint(0, 1, 1).is_err());
    assert!(game.add_skill_hint(20001, 0, 1).is_err());
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn group_storage_keeps_order_at_and_beyond_the_inline_limit() -> Result<()> {
    for size in [0, 1, 25, 32, 33, 65] {
        let groups = (1..=size).map(|id| 2 * id);
        let mut expected: Vec<u32> = groups.clone().collect();
        let mut choices = HintChoices::new(groups)?;
        let mut rng = StdRng::seed_from_u64(17);
        let mut reference = rng.clone();
        while let Some(&group) = expected.choose(&mut reference) {
            assert_eq!(choices.choose(&mut rng), Some(group));
            expected.retain(|&id| id != group);
            choices.remove(group)?;
        }
        assert_eq!(choices.choose(&mut rng), None);
        assert_eq!(rng, reference);
    }
    let mut ids = [1, 3, 9].into_iter();
    let unknown = std::iter::from_fn(|| ids.next());
    assert_eq!(HintChoices::new(unknown)?.remaining(), [1, 3, 9]);
    Ok(())
}

fn double_hint_game() -> Result<IslandGame> {
    let game = test_game()?;
    // 日服的 30298 是唯一有池的普通卡。用完整人头映射检查加牵绊的时点。
    let mut cfg = umaai::Config::load_from_data_root(testing::data_dir(), None)?;
    cfg.sim.cards = vec![302984, 302574];
    crate::build_game(&cfg, game.data.clone())
}

fn award_with_vec(game: &mut IslandGame, draws: usize, rng: &mut StdRng) -> Result<()> {
    let (pool, rank) = game.card_hints(0)?.context("缺少灵感池")?;
    let mut candidates: Vec<_> = game.available_groups(pool).collect();
    for _ in 0..draws {
        let Some(&group) = candidates.choose(rng) else {
            break;
        };
        game.award_hint_group(0, group)?;
        if draws > 1 && matches!(pool.reward(group, rank)?, HintReward::Skill { .. }) {
            candidates.retain(|&id| id != group);
        }
    }
    Ok(())
}

#[test]
fn hint_draws_match_vec_rewards_first_error_and_rng() -> Result<()> {
    let mut game = double_hint_game()?;
    for (bond, draws) in [(79, 1), (80, 2)] {
        game.base.deck[0].friendship = bond;
        game.persons[0].friendship = bond;
        for seed in 0..64 {
            for total in [0, i32::MAX - 3, i32::MAX] {
                let mut actual = game.clone();
                actual.base.uma.total_hints = total;
                let mut expected = actual.clone();
                let mut rng = StdRng::seed_from_u64(seed);
                let mut reference = rng.clone();
                let result = actual.award_hint(0, &mut rng);
                let original = award_with_vec(&mut expected, draws, &mut reference);
                assert_eq!(result.map_err(|e| e.to_string()), original.map_err(|e| e.to_string()));
                assert_eq!(actual, expected, "牵绊 {bond} 种子 {seed}");
                assert_eq!(rng, reference);
            }
        }
    }
    Ok(())
}

#[test]
fn double_hint_can_collect_the_only_remaining_stat_group_twice() -> Result<()> {
    let mut game = double_hint_game()?;
    game.base.deck[0].friendship = 80;
    game.persons[0].friendship = 80;
    let (pool, rank) = game.card_hints(0)?.context("缺少灵感池")?;
    for id in pool.candidates(|_, _| true) {
        if let HintReward::Skill { group, rarity, .. } = pool.reward(id, rank)? {
            game.add_skill_hint(group, rarity, 5)?;
        }
    }
    let speed = game.base.uma.five_status[0];
    let mut expected = game.clone();
    let mut rng = StdRng::seed_from_u64(17);
    let mut reference = rng.clone();
    game.award_hint(0, &mut rng)?;
    award_with_vec(&mut expected, 2, &mut reference)?;
    assert_eq!(game.base.uma.five_status[0], speed + 12);
    assert_eq!(game, expected);
    assert_eq!(rng, reference);
    Ok(())
}

#[test]
fn double_hint_uses_one_card_and_adds_training_bond_only_once() -> Result<()> {
    let mut game = double_hint_game()?;
    let initial = game.base.uma.clone();
    for (bond, expected) in [(79, 1), (80, 2), (81, 2), (96, 2)] {
        game.base.deck[0].friendship = bond;
        game.persons[0].friendship = bond;
        for seed in 0..32 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut construction = game.clone();
            construction.award_support_hint(&mut rng)?;
            assert_eq!(construction.base.deck[0].friendship, bond);
            let mut training = game.clone();
            training.award_training_hint(0, &mut rng)?;
            assert_eq!(training.base.deck[0].friendship, (bond + 5).min(100));
            assert_eq!(training.persons[0].friendship, training.base.deck[0].friendship);
            for result in [construction, training] {
                let stats = (result.base.uma.five_status[0] - initial.five_status[0]) / 6;
                assert!(result.hints.iter().all(|(_, _, level)| level == 3));
                assert_eq!(stats + result.hints.iter().count() as i32, expected);
            }
        }
    }
    Ok(())
}

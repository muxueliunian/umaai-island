//! 逐一枚举重伤的十种无放回组合，独立核对失败条件下的期望。

use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::{Ill, UmaFlags};
use umasim::trainer::RandomTrainer;

use super::*;
use crate::game::test_game;

fn panel() -> Result<IslandGame> {
    let mut game = test_game()?;
    game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(7))?;
    assert!(game.next());
    game.reset_distribution();
    game.uma.vital = 30;
    game.uma.motivation = 5;
    game.uma.five_status = [1210, 13, 1197, 712, 3];
    Ok(game)
}

fn preview_failure(game: &IslandGame, slot: u8) -> Result<TrainingFailure> {
    let preview = game.training_preview(&Action::Train(slot))?;
    Ok(TrainingFailure {
        rate: preview.failure_rate,
        vitality: preview.failure_vitality,
    })
}

#[test]
fn failure_matches_all_ten_pairs_and_is_smooth_through_thirty_percent() -> Result<()> {
    let game = panel()?;
    let saved = game.clone();
    let value = IslandValue::default();
    let board = value.action_board(&game)?;
    let failure = preview_failure(&game, 0)?;
    assert_eq!(failure.rate, 39);
    let light = board.marginal(0, 1210, 1204) - board.mood(1) - 0.33 * board.cure();
    let mut severe = board.recover(10) - board.mood(3) - 0.50 * board.cure();
    for a in 0..5 {
        for b in a + 1..5 {
            for (i, &before) in game.uma().five_status.iter().enumerate() {
                let loss = 10 * (i32::from(i == 0) + i32::from(i == a || i == b));
                severe += board.marginal(i, before, (before - loss).max(0)) / 10.0;
            }
        }
    }
    assert!((severe - light).abs() > 1.0);
    for rate in [0, 1, 29, 30, 31, 39, 99, 100] {
        let p = f64::from(rate) / 100.0;
        let expected = (1.0 - p) * light + p * severe;
        let actual = board.failure(0, TrainingFailure { rate, ..failure })?;
        assert!((actual - expected).abs() < 1e-9, "{rate}%");
    }
    assert_eq!(game, saved);
    Ok(())
}

#[test]
fn injury_prices_only_lost_mood_luck_and_new_illness() -> Result<()> {
    let mut game = panel()?;
    let failure = preview_failure(&game, 0)?;
    let value = IslandValue::new(IslandTrainerConfig {
        status_weights: [0.0; 5],
        vital_weight: 0.0,
        motivation_weight: 100.0,
        failure_penalty: 250.0,
        ..Default::default()
    });
    // 干劲每级 100 分，幸运保护和练习上手各 40 分，首次患病扣 400 分。
    let hit = 0.61 * 0.33 + 0.39 * 0.50;
    for (mood, lucky, good, illness, expected) in [
        (1, 0, false, Ill::NONE, -400.0 * hit),
        (2, 0, true, Ill::NONE, -100.0 - 440.0 * hit),
        (2, 2, true, Ill::NONE, -100.0 - 40.0 * hit),
        (2, 0, false, Ill::HEADACHE, -100.0),
        (2, 0, false, Ill::BAD_TRAINER, -100.0),
    ] {
        game.uma.motivation = mood;
        game.uma.flags = UmaFlags {
            lucky_count: lucky,
            good_trainer: good,
            bad_trainer: illness.contains(Ill::BAD_TRAINER),
            ill: illness,
            ..Default::default()
        };
        let board = value.action_board(&game)?;
        let actual = board.failure(0, failure)?;
        assert!((actual - expected).abs() < 1e-9);
    }
    Ok(())
}

#[test]
fn wisdom_failure_has_no_injury_cost() -> Result<()> {
    let mut game = panel()?;
    game.uma.vital = 10;
    let failure = preview_failure(&game, 4)?;
    let value = IslandValue::default();
    let board = value.action_board(&game)?;
    let actual = board.failure(4, failure)?;
    assert_eq!(actual, board.recover(5));
    Ok(())
}

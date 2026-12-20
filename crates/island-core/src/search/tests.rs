mod event;

use std::sync::Arc;

use umaai::Config;
use umaai_core::RolloutSeeds;
use umasim::search::{FlatSearchGame, RiskPick, RolloutOutcome, TerminalRecord};

use super::*;
use crate::game::test_game;
use crate::{HomeCommands, IslandData, build_game, testing};

/// Race 搜索返回与候选对齐的统计
#[test]
fn race_search_returns_aligned_stats() -> Result<()> {
    let dir = testing::data_dir();
    umaai_core::Data::init(&dir)?;
    let cfg = Config::load_from_data_root(&dir, None)?;
    let data = Arc::new(IslandData::load(testing::data_dir())?);
    let mut game = build_game(&cfg, data)?;
    game.set_rule_master(cfg.sim.seed);
    game.run_stage(&umasim::trainer::RandomTrainer, &mut StdRng::seed_from_u64(7))?;
    assert!(game.next());
    let search_cfg = SearchConfig {
        search_n: 8,
        ..SearchConfig::default()
    };
    let before = game.clone();
    let example = search_example(&game, search_cfg.clone(), 7)?;
    assert_eq!(game, before);
    game.set_rule_master(cfg.sim.seed.wrapping_add(1));
    assert_eq!(example, search_example(&game, search_cfg, 7)?);
    assert_eq!(game.list_actions()?[example.best_idx], example.best_action);
    assert!(example.candidate_n.iter().all(|n| *n > 0));
    assert!(example.candidate_means.iter().all(|v| v.is_finite()));
    assert_eq!(
        example.candidate_n.len(),
        example.candidate_means.len(),
        "候选统计逐项对齐"
    );
    assert!(example.candidate_n.iter().all(|n| *n <= 8), "每候选不超过 search_n");
    assert!(example.best_idx < example.candidate_means.len(), "中选下标落在候选内");
    Ok(())
}

fn root(day: i32, stage: Stage) -> Result<IslandGame> {
    let mut game = test_game()?;
    let mut rng = StdRng::seed_from_u64(15);
    while game.turn() + 1 != day || game.stage() != stage.into() {
        game.run_stage(&IslandTrainer::default(), &mut rng)?;
        assert!(game.next());
    }
    Ok(game)
}

#[test]
fn official_terminal_and_pt_preference_are_independent() -> Result<()> {
    let mut game = test_game()?;
    game.uma_mut().skill_pt = 137;
    game.uma_mut().total_hints = 3;
    let official = game.uma().calc_score()?;
    let parts = game.uma().score_parts()?;
    assert_eq!(game.search_score(1.0)?, f64::from(official));
    assert_eq!(game.search_score(2.0)?, f64::from(official + parts.pt));
    let mut stats = IslandTerminalStats::default();
    IslandTerminal::of(&game).accumulate_into(&mut stats);
    assert_eq!(stats.pt.mean(), f64::from(game.uma().total_pt()?));
    assert_eq!(stats.official_score.mean(), f64::from(official));
    assert_eq!(stats.career_failed.mean(), 0.0);

    let mut config = IslandConfig::default();
    for (hand, rate, expected) in [(1.0, None, 1.0), (1.5, None, 1.5), (1.5, Some(0.9), 0.9)] {
        config.trainer.pt_favor_rate = hand;
        config.search.pt_favor_rate = rate;
        let trainer = IslandSearchTrainer::new(config.clone())?;
        for search in [&trainer.policy.search, &trainer.policy.coarse] {
            assert_eq!(search.config().pt_favor_rate, expected);
            assert_eq!(search.config().max_depth, 0);
            assert_eq!(search.config().scheme, SearchScheme::Race);
        }
    }
    config.search.search_n = 0;
    assert!(IslandSearchTrainer::new(config).is_err());
    assert!(search_example(&game, SearchConfig::default().with_max_depth(1), 0).is_err());
    Ok(())
}

#[test]
fn failed_career_cannot_win_on_its_remaining_score() -> Result<()> {
    let mut game = root(12, Stage::Train)?;
    game.set_home_commands(12, HomeCommands::new(&[401], &[401], None))?;
    game.record_missed_target(12)?;
    let terminal = IslandTerminal::of(&game);
    assert_eq!(terminal.career_failed, 1.0);
    assert_eq!(terminal.official_score, f64::from(game.uma().calc_score()?));
    assert_eq!(game.search_score(1.0)?, -50_000.0);
    assert_eq!(game.search_score(2.0)?, -50_000.0);
    Ok(())
}

#[test]
fn narrow_plan_race_maps_winner_back_to_the_original_actions() -> Result<()> {
    let game = root(3, Stage::Plan)?;
    let before = game.clone();
    let actions = game.list_actions()?;
    assert!(actions.len() > 4);
    let mut config = IslandConfig::default();
    config.search.search_n = 2;
    config.search.plan_coarse_n = 1;
    config.search.plan_coarse_keep = 2;
    assert!(!config.search.darc_enabled);
    let trainer = IslandSearchTrainer::new(config.clone())?;
    assert!(trainer.policy.recheck.is_none());
    let mut rng = StdRng::seed_from_u64(51);
    let finished = trainer.decide(&game, &actions, &mut rng.clone())?;
    assert_eq!(finished.risk_pick, None);
    let out = finished.output;
    assert_eq!(out.actions.len(), 2);
    assert!(out.action_results.iter().all(|result| result.count() == 2));
    let picked = trainer.select_action(&game, &actions, &mut rng)?;
    assert_eq!(picked, out.actions[out.best_action_idx]);
    assert_eq!(game, before);
    let mut observed_rng = StdRng::seed_from_u64(51);
    let sample = ObservedSearch::sample_root(config.clone(), &game, &actions, &mut observed_rng)?;
    assert_eq!(sample.selected, picked);
    assert_eq!(observed_rng, rng);
    assert_eq!(sample.totals.succeeded(), 4 + 2 * 2);
    let coarse = sample.coarse.context("缺少粗筛记录")?;
    let fine = sample.fine.context("缺少精搜记录")?;
    assert_eq!(coarse.probe.planned, [1; 4]);
    assert_eq!(fine.probe.planned, [2; 2]);
    assert_eq!(fine.output.actions, out.actions);
    assert!(out.actions.iter().all(|i| coarse.output.actions.contains(i)));
    assert_eq!(fine.output.terminal_results, out.terminal_results);
    let mut online_rng = StdRng::seed_from_u64(51);
    let online = trainer.search_online(&game, &actions, &mut online_rng)?;
    assert_eq!(online.output.actions, out.actions);
    assert_eq!(online.output.terminal_results, out.terminal_results);
    assert_eq!(online.output.best_action_idx, out.best_action_idx);
    let hand = trainer.policy.hand.select_action(&game, &actions, &mut rng.clone())?;
    assert_eq!(online.hand_index, hand);
    assert_eq!(online.recheck.samples_per_action(), 1);
    assert_eq!(online_rng, rng);
    assert_eq!(game, before);
    let mut untouched = rng.clone();
    assert_eq!(trainer.shortlist(&game, &actions[..2], &mut untouched, drop)?, [0, 1]);
    assert_eq!(rng, untouched);

    // 开局门控为零，启用复评不会改变本次计划或下一次搜索的决策流位置。
    config.search.darc_enabled = true;
    let enabled = IslandSearchTrainer::new(config)?;
    let mut with_recheck = StdRng::seed_from_u64(51);
    assert_eq!(enabled.select_action(&game, &actions, &mut with_recheck)?, picked);
    assert_eq!(with_recheck, rng);
    let mut risk_rng = StdRng::seed_from_u64(51);
    let reused = enabled.search_online(&game, &actions, &mut risk_rng)?;
    assert_eq!(reused.recheck.basis()?, online.recheck.basis()?);
    assert_eq!(reused.output.terminal_results, online.output.terminal_results);
    assert_eq!(reused.hand_index, online.hand_index);
    assert_eq!(risk_rng, rng);
    assert_eq!(game, before);
    Ok(())
}

#[test]
fn online_review_pairs_actual_and_hand_without_advancing_the_decision_stream() -> Result<()> {
    fn thread_safe<T: Send + Sync>() {}
    thread_safe::<PairedReview>();
    let game = root(75, Stage::Train)?;
    let actions = game.list_actions()?;
    assert!(actions.len() > 1);
    let mut config = IslandConfig::default();
    for (n, per_action) in [(1, 0), (7, 3), (300, 128)] {
        config.search.search_n = n;
        let trainer = IslandSearchTrainer::new(config.clone())?;
        let mut rng = StdRng::seed_from_u64(42);
        let mut original = rng.clone();
        let online = trainer.search_online(&game, &actions, &mut rng)?;
        let control = trainer.search_root(&game, &actions, &mut original)?;
        assert_eq!(online.output.terminal_results, control.terminal_results);
        assert_eq!(online.output.best_action_idx, control.best_action_idx);
        assert_eq!(rng, original);
        let review = online.recheck;
        assert_eq!(review.samples_per_action(), per_action);
        if per_action == 0 {
            assert!(review.basis().is_err());
            continue;
        }
        let hand = online.hand_index;
        let same = review.evaluate(hand)?;
        assert!(same.same_as_hand);
        assert_eq!(same.hand_official, same.actual_official);
        assert_eq!(same.total_samples, per_action);
        let other = (hand + 1) % actions.len();
        let corrected = review.evaluate(other)?;
        assert_eq!(review.evaluate(hand)?, same);
        let again = trainer.search_online(&game, &actions, &mut StdRng::seed_from_u64(42))?;
        assert!(review.same_root(&again.recheck));
        let paired = again.recheck.evaluate(other)?;
        assert_eq!(corrected, paired);
        assert_eq!(paired.hand_official, same.hand_official);
        assert_eq!(paired.total_samples, per_action * 2);
        // 同时评两项作为对照，分开的两次复评必须逐项复用同一批独立场景。
        let seed = umaai_core::rng::decision_seed(game.rule_master().context("缺少种子")?, 74, 1, 0);
        let pair = [actions[hand].clone(), actions[other].clone()];
        let expected = independent_search(&trainer.policy.search, per_action).search(
            &game,
            &pair,
            &mut StdRng::seed_from_u64(seed),
            IslandTerminal::of,
        )?;
        assert_eq!(paired.hand_official, expected.terminal_results[0].official_score.mean());
        assert_eq!(
            paired.actual_official,
            expected.terminal_results[1].official_score.mean()
        );
        assert_eq!(again.recheck.evaluate(other)?, paired);
        assert_eq!(rng, original);
    }
    Ok(())
}

#[test]
fn same_root_requires_the_same_rollout_weights_even_when_the_hand_is_unchanged() -> Result<()> {
    let game = root(75, Stage::Train)?;
    let actions = game.list_actions()?;
    let review =
        |config| IslandSearchTrainer::new(config)?.search_online(&game, &actions, &mut StdRng::seed_from_u64(3));
    let mut config = IslandConfig::default();
    config.search.search_n = 2;
    let first = review(config.clone())?;
    // T75 已清券，两份基策在当前根上选择相同，但估值配置不同。
    config.trainer.ticket_weight += 1.0;
    let other = review(config)?;
    assert_eq!(first.hand_index, other.hand_index);
    assert_eq!(first.output.actions, other.output.actions);
    assert!(!first.recheck.same_root(&other.recheck));
    Ok(())
}

#[test]
fn observed_forced_action_neither_samples_nor_advances_the_rng() -> Result<()> {
    let game = root(78, Stage::Train)?;
    let actions = game.list_actions()?;
    assert_eq!(actions.len(), 1);
    let mut config = IslandConfig::default();
    let mut rng = StdRng::seed_from_u64(999);
    let before = rng.clone();
    let sample = ObservedSearch::sample_root(config.clone(), &game, &actions, &mut rng)?;
    assert_eq!(sample.selected, 0);
    assert!(sample.coarse.is_none() && sample.fine.is_none());
    assert_eq!(sample.totals.succeeded(), 0);
    assert_eq!(rng, before);
    config.search.darc_enabled = true;
    assert!(ObservedSearch::sample_root(config, &game, &actions, &mut rng).is_err());
    Ok(())
}

#[test]
fn independent_uniform_recheck_uses_the_full_capped_budget() -> Result<()> {
    let game = root(77, Stage::Train)?;
    let before = game.clone();
    let actions = game.list_actions()?;
    let rng = StdRng::seed_from_u64(33);
    let snapshot = rng.clone();
    let mut config = IslandConfig::default();
    config.search.darc_enabled = true;
    config.search.pt_favor_rate = Some(2.0);
    for (budget, expected) in [(3, 3), (300, 256)] {
        config.search.search_n = budget;
        let trainer = IslandSearchTrainer::new(config.clone())?;
        let recheck = trainer.policy.recheck.as_ref().context("缺少独立复评器")?;
        assert_eq!(trainer.policy.search.config().scheme, SearchScheme::Race);
        assert_eq!(recheck.config().search_n, expected);
        assert!(!recheck.config().use_ucb);
        let mean = reestimate(recheck, &game, &actions, 1, &rng)?;
        let mut independent = recheck_rng(&rng, game.turn(), 1);
        assert_ne!(independent, rng);
        assert_ne!(independent, recheck_rng(&rng, game.turn(), 0));
        let out = recheck.search(&game, &actions[1..2], &mut independent, IslandTerminal::of)?;
        assert_eq!(out.action_results[0].count() as usize, expected);
        assert_eq!(out.terminal_results[0].official_score.mean(), mean);
        assert_ne!(out.action_results[0].mean(), mean, "复评必须使用官方评分");
        assert!(reestimate(recheck, &game, &[Action::Train(5)], 0, &rng).is_err());
        assert_eq!(rng, snapshot);
        assert_eq!(game, before);
    }
    Ok(())
}

// 用固定的 CRN 分布验证引擎确实做出风险裁决。首个候选稳定，另一个只有一槽取得高分。
fn synthetic_race(trainer: &IslandSearchTrainer, game: &IslandGame, failure: bool) -> Result<RiskPick> {
    let mut rng = StdRng::seed_from_u64(33);
    let lucky = RolloutSeeds::from_rng(&mut rng.clone()).seed_at(0);
    let search = &trainer.policy.search;
    let primed = search.sample_race_first(game, 2, &mut rng, |g, i, seed| {
        let score = match (g.turn(), i) {
            (0, _) => 300.0,
            (_, 0) => 400.0,
            _ if seed == lucky => 1200.0,
            _ => 0.0,
        };
        Ok(RolloutOutcome {
            score,
            terminal: IslandTerminal {
                official_score: score,
                career_failed: f64::from(u8::from(failure && i == 1 && seed == lucky)),
                ..IslandTerminal::of(g)
            },
        })
    })?;
    // 两个合成候选的分布均值都是 300（第二回合起稳定候选升至 400）。
    let rechecked = std::cell::Cell::new(None);
    let estimate = |pick| {
        rechecked.set(Some(pick));
        Ok(if game.turn() > 0 && pick == 0 { 400.0 } else { 300.0 })
    };
    let result = trainer
        .history
        .finish(game, primed, 0, &trainer.policy.scope.risk, estimate)?;
    assert_eq!(result.mean_best_action_idx, 0);
    let pick = result.risk_pick.context("缺少风险裁决")?;
    assert_eq!(pick.index, result.output.best_action_idx);
    assert_eq!(rechecked.get(), Some(pick.index));
    Ok(pick)
}

#[test]
fn darc_uses_live_luck_and_applies_a_nonzero_penalty_only_when_safe() -> Result<()> {
    fn parallel<T: Clone + Send + Sync>() {}
    parallel::<IslandSearchTrainer>();
    let mut config = IslandConfig::default();
    config.search.darc_enabled = true;
    config.search.search_n = 4;
    let first = root(1, Stage::Train)?;
    let mut next = root(13, Stage::Train)?;
    next.set_fan_count(13, 100_000)?;
    next.uma_mut().flags.ill = umaai_core::Ill::NONE;

    // 默认 μ=0，右尾仍参与排序，但中位数护栏不扣分。
    let default_risk = IslandSearchTrainer::new(config.clone())?;
    synthetic_race(&default_risk, &first, false)?;
    let plan = root(24, Stage::Plan)?;
    let blocked_plan = synthetic_race(&default_risk.clone(), &plan, false)?;
    assert_eq!((blocked_plan.lambda, blocked_plan.index), (0.0, 0));
    let tail = synthetic_race(&default_risk, &next, false)?;
    assert!(tail.lambda > 0.0 && tail.ucvar > tail.mean);
    assert_eq!((tail.penalty, tail.index), (0.0, 1));

    config.search.risk.mu = 0.01;
    config.search.risk.delta_floor = 0.0;
    let trainer = IslandSearchTrainer::new(config)?;
    let independent = trainer.clone();
    assert_eq!(synthetic_race(&trainer, &first, false)?.lambda, 0.0);
    let branch = trainer.clone();
    let pick = synthetic_race(&trainer, &next, false)?;
    assert!(pick.lambda > 0.0 && pick.penalty > 0.0);
    assert_eq!(pick.lambda, tail.lambda);
    assert!(pick.objective < tail.objective);
    assert_eq!(pick.index, 1);
    assert_eq!(synthetic_race(&trainer, &next, false)?, pick);
    assert_eq!(synthetic_race(&independent, &next, false)?.lambda, 0.0);
    let blocked = synthetic_race(&branch, &next, true)?;
    assert_eq!((blocked.lambda, blocked.index), (0.0, 0));
    assert_eq!(synthetic_race(&trainer, &first, false)?.lambda, 0.0);
    assert_eq!(synthetic_race(&trainer, &next, false)?, pick);
    Ok(())
}

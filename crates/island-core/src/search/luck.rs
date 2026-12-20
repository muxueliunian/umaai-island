//! 每个搜索训练员维护一份离线决策历史。首轮观测仅试算，精搜成功后一次性提交。

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, anyhow, ensure};
use umasim::game::Game;
use umasim::luck::{ActualChoiceInput, DecisionInput, DecisionSurface, LuckTracker, P90Config};
use umasim::search::{ActionResult, RaceFinish, RacePrimed, RiskConfig, RiskContext, RiskGate, RolloutOutcome};

use super::{IslandTerminal, IslandTerminalStats};
use crate::{IslandGame, MAX_TURN, Stage};

struct Session {
    tracker: LuckTracker,
    previous: Option<ObservationStart>,
}

struct ObservationStart {
    turn: i32,
    surface: DecisionSurface,
    prior: LuckTracker,
    #[cfg(test)]
    context: RiskContext,
}

impl Session {
    fn prior(&self, input: DecisionInput) -> LuckTracker {
        let mut tracker = self.tracker.clone();
        if let Some(last) = &self.previous {
            if input.turn == 0 || input.turn < last.turn {
                tracker.reset();
            } else if input.turn == last.turn && input.surface == last.surface {
                return last.prior.clone();
            }
        }
        tracker
    }
}

/// 同局追踪器。克隆训练员时共享不可变的已提交观测，后续独立推进。
pub(super) struct History(Mutex<Arc<Session>>);

impl Clone for History {
    fn clone(&self) -> Self {
        let state = match self.0.lock() {
            Ok(state) => state.clone(),
            Err(poison) => poison.into_inner().clone(),
        };
        Self(Mutex::new(state))
    }
}

impl History {
    pub(super) fn new() -> Result<Self> {
        let tracker = LuckTracker::new(P90Config::default(), MAX_TURN)?;
        Ok(Self(Mutex::new(Arc::new(Session { tracker, previous: None }))))
    }

    fn lock(&self) -> Result<MutexGuard<'_, Arc<Session>>> {
        self.0.lock().map_err(|_| anyhow!("运气追踪状态不可用"))
    }

    pub(super) fn finish<F>(
        &self,
        game: &IslandGame,
        primed: RacePrimed<'_, IslandGame, F, IslandTerminal>,
        hand: usize,
        config: &RiskConfig,
        recheck: impl FnOnce(usize) -> Result<f64>,
    ) -> Result<RaceFinish<IslandTerminalStats>>
    where
        F: Fn(&IslandGame, usize, u64) -> Result<RolloutOutcome<IslandTerminal>> + Sync,
    {
        let first = primed.first_round();
        let mut input = observation(
            game,
            first.terminal_results,
            first.action_results,
            hand,
            first.leader_idx,
        )?;
        // 冻结风险时优先使用手写基准的波动，避免首轮选优影响风险预算。
        let hand_sigma = first
            .terminal_results
            .get(hand)
            .context("缺少基策统计")?
            .official_score
            .stdev();
        if hand_sigma.is_finite() && hand_sigma > 0.0 {
            input.rollout_stdev = hand_sigma;
        }
        // 只在取得快照和提交时持锁。并行精搜与独立复评都使用同一份历史。
        let start = self.lock()?.clone();
        let prior = start.prior(input);
        let context = preview(&prior, input, gate(game, config, first.terminal_results)?)?;
        let finished = primed.finish(Some((config, context)))?;
        let out = &finished.output;
        let final_input = observation(
            game,
            &out.terminal_results,
            &out.action_results,
            hand,
            out.best_action_idx,
        )?;
        let chosen = out.terminal_results.get(out.best_action_idx).context("终局下标越界")?;
        let unbiased = recheck(out.best_action_idx)?;
        let mut tracker = prior.clone();
        tracker.observe_decision(final_input)?;
        tracker.record_actual(ActualChoiceInput {
            hand_official_score: final_input.hand_official_score,
            // 自博弈严格执行裁决。遗憾差两端同口径，独立样本只进入技术和下一步运气分解。
            best_official_score: chosen.official_score.mean(),
            actual_official_score: chosen.official_score.mean(),
            unbiased_actual_official_score: Some(unbiased),
        })?;
        let next = Arc::new(Session {
            previous: Some(ObservationStart {
                turn: input.turn,
                surface: input.surface,
                prior,
                #[cfg(test)]
                context,
            }),
            tracker,
        });
        let mut state = self.lock()?;
        ensure!(
            Arc::ptr_eq(&state, &start),
            "自博弈历史已被其他决策更新，无法提交本次观测"
        );
        *state = next;
        Ok(finished)
    }
}

fn observation(
    game: &IslandGame,
    stats: &[IslandTerminalStats],
    scores: &[ActionResult],
    hand: usize,
    pick: usize,
) -> Result<DecisionInput> {
    let baseline = stats.get(hand).context("基策候选下标越界")?;
    let chosen = stats.get(pick).context("搜索候选下标越界")?;
    let sigma = chosen.official_score.stdev();
    let rollout_stdev = if sigma.is_finite() && sigma > 0.0 {
        sigma
    } else {
        scores.get(pick).context("缺少搜索分统计")?.stdev()
    };
    let best = stats
        .iter()
        .map(|s| s.official_score.mean())
        .fold(f64::NEG_INFINITY, f64::max);
    Ok(DecisionInput {
        turn: game.turn(),
        surface: if game.stage() == Stage::Plan.into() {
            DecisionSurface::Auxiliary
        } else {
            DecisionSurface::Train
        },
        hand_official_score: baseline.official_score.mean(),
        best_official_score: best,
        rollout_stdev,
        career_failed_rate: chosen.career_failed.mean(),
        hard_quit_triggered: false,
    })
}

fn preview(prior: &LuckTracker, input: DecisionInput, gate: RiskGate) -> Result<RiskContext> {
    let mut tracker = prior.clone();
    tracker.observe_decision(input)?;
    Ok(RiskContext {
        z_luck: tracker.z_luck(),
        sigma_rem: tracker.sigma_rem(),
        gate,
    })
}

// 建设保留独立复评与历史记录，但与临近目标、评价未达标或生涯失败风险一样只按均值选择。
fn gate(game: &IslandGame, config: &RiskConfig, stats: &[IslandTerminalStats]) -> Result<RiskGate> {
    let state = game.eval_state();
    let turn = game.turn();
    let tight = state.window.is_some_and(|window| {
        i32::from(window.check_point_turn()) - (turn + 1) <= 2 && state.points < u32::from(window.target())
    });
    let day = usize::try_from(turn)? + 1;
    let mut target = false;
    for date in day..=(day + 2).min(usize::try_from(MAX_TURN + 1)?) {
        if game.projected_goal_race(date)? {
            target = true;
            break;
        }
    }
    Ok(RiskGate {
        early_turn: turn < config.min_turn,
        obligation_pending: target || game.fan_shortfall()? > 0,
        scenario_blocked: game.stage() == Stage::Plan.into()
            || tight
            || stats.iter().any(|row| row.career_failed.mean() > 0.0),
        ill: !game.uma().flags.ill.is_empty(),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use umaai::Config;
    use umaai_core::Data;
    use umaai_core::gamedata::{EventChoice, EventData};
    use umasim::game::Trainer;

    use super::*;
    use crate::{Action, IslandConfig, IslandData, IslandSearchTrainer, IslandTrainer, build_game, testing};

    #[test]
    fn tracker_uses_the_final_zero_based_turn_as_its_bound() -> Result<()> {
        let mut tracker = History::new()?.lock()?.tracker.clone();
        let mut input = DecisionInput {
            turn: MAX_TURN,
            surface: DecisionSurface::Train,
            hand_official_score: 100.0,
            best_official_score: 100.0,
            rollout_stdev: 0.0,
            career_failed_rate: 0.0,
            hard_quit_triggered: false,
        };
        tracker.observe_decision(input)?;
        input.turn += 1;
        assert!(tracker.observe_decision(input).is_err());
        Ok(())
    }

    #[test]
    fn stateless_searches_leave_selfplay_history_untouched() -> Result<()> {
        let mut game = crate::game::test_game()?;
        let mut rng = StdRng::seed_from_u64(51);
        game.run_stage(&IslandTrainer::default(), &mut rng)?;
        assert!(game.next());
        let actions = [Action::Train(0), Action::Train(1)];
        let mut config = IslandConfig::default();
        config.search.search_n = 2;
        let mut control = rng.clone();
        let baseline = IslandSearchTrainer::new(config.clone())?.search_root(&game, &actions, &mut control)?;
        config.search.darc_enabled = true;
        let trainer = IslandSearchTrainer::new(config)?;
        let mut online_rng = rng.clone();
        let bridge = trainer.search_root(&game, &actions, &mut rng)?;
        let online = trainer.search_online(&game, &actions, &mut online_rng)?;
        assert_eq!(rng, control);
        assert_eq!(online_rng, control);
        assert_eq!(bridge.terminal_results, baseline.terminal_results);
        assert_eq!(online.output.terminal_results, baseline.terminal_results);
        assert_eq!(bridge.best_action_idx, baseline.best_action_idx);
        assert_eq!(online.output.best_action_idx, baseline.best_action_idx);
        assert_eq!(online.recheck.evaluate_hand()?.total_samples, 1);
        assert!(trainer.history.lock()?.previous.is_none());
        Ok(())
    }

    #[test]
    fn a_decision_finishing_late_cannot_overwrite_a_newer_commit() -> Result<()> {
        let mut game = crate::game::test_game()?;
        let mut rng = StdRng::seed_from_u64(12);
        game.run_stage(&IslandTrainer::default(), &mut rng)?;
        assert!(game.next());
        let mut config = IslandConfig::default();
        config.search.search_n = 2;
        config.search.darc_enabled = true;
        let trainer = IslandSearchTrainer::new(config)?;
        let policy = &trainer.policy;
        let primed = policy.search.sample_race_first(&game, 2, &mut rng, |g, _, _| {
            Ok(RolloutOutcome {
                score: 100.0,
                terminal: IslandTerminal::of(g),
            })
        })?;
        let mut published = None;
        let recheck = |_| {
            // 在先发请求复评期间完成另一份决策，控制交错顺序，不依赖线程时序。
            assert!(trainer.history.0.try_lock().is_ok());
            let actions = [Action::Train(0), Action::Train(1)];
            trainer.select_action(&game, &actions, &mut StdRng::seed_from_u64(42))?;
            published = Some(trainer.history.lock()?.clone());
            Ok(100.0)
        };
        let conflict = trainer.history.finish(&game, primed, 0, &policy.scope.risk, recheck);
        assert!(conflict.is_err());
        let current = trainer.history.lock()?;
        assert!(Arc::ptr_eq(&current, &published.context("缺少提交的观测")?));
        Ok(())
    }

    #[test]
    fn first_round_uses_hand_sigma_and_only_the_recheck_updates_pending_luck() -> Result<()> {
        let mut game = crate::game::test_game()?;
        let mut rng = StdRng::seed_from_u64(12);
        game.run_stage(&IslandTrainer::default(), &mut rng)?;
        assert!(game.next());
        let mut config = IslandConfig::default();
        config.search.search_n = 2;
        config.search.darc_enabled = true;
        let trainer = IslandSearchTrainer::new(config)?;
        let policy = &trainer.policy;
        let first = umaai_core::RolloutSeeds::from_rng(&mut rng.clone()).seed_at(0);
        let primed = policy.search.sample_race_first(&game, 2, &mut rng, |g, i, seed| {
            let score = match i {
                0 if seed == first => 50.0,
                0 => 150.0,
                _ => 200.0,
            };
            Ok(RolloutOutcome {
                score,
                terminal: IslandTerminal {
                    official_score: score,
                    ..IslandTerminal::of(g)
                },
            })
        })?;
        let recheck = |pick| {
            assert_eq!(pick, 1);
            assert!(trainer.history.0.try_lock().is_ok(), "复评期间不应持有历史锁");
            Ok(125.0)
        };
        trainer.history.finish(&game, primed, 0, &policy.scope.risk, recheck)?;
        let state = trainer.history.lock()?;
        let frozen = state.previous.as_ref().context("缺少首轮观测")?.context;
        let committed = state.tracker.snapshot().context("缺少提交观测")?;
        assert!(frozen.sigma_rem.context("缺少预览波动")? > committed.sigma_rem);
        assert_eq!(committed.delta_skill, Some(25.0));
        assert_eq!(committed.total_regret, 0.0);
        Ok(())
    }

    #[test]
    fn gate_follows_alternate_goal_dates_through_the_final_turn() -> Result<()> {
        let dir = testing::data_dir();
        Data::init(&dir)?;
        let mut cfg = Config::load_from_data_root(&dir, None)?;
        cfg.sim.uma = 108101;
        let mut game = build_game(&cfg, IslandData::load(&dir)?.into())?;
        game.set_rule_master(cfg.sim.seed);
        let mut rng = StdRng::seed_from_u64(cfg.sim.seed);
        let trainer = IslandTrainer::default();
        let pending = |game: &IslandGame| -> Result<bool> {
            assert_eq!(game.fan_shortfall()?, 0);
            Ok(gate(game, &RiskConfig::default(), &[])?.obligation_pending)
        };
        loop {
            if game.stage() == Stage::Train.into() {
                match game.turn() + 1 {
                    1 => game.set_fan_count(1, 100_000)?,
                    68 | 77 | 78 => assert!(pending(&game)?),
                    69 => {
                        // 默认 T69 已列入门控，明确跳过时，视界末端 T71 仍有目标。
                        let mut late = game.clone();
                        late.set_target_branch(69, None)?;
                        assert!(pending(&late)?);
                    }
                    70 => assert!(!pending(&game)?, "T69 已完成同一目标，T71 不再占用行动"),
                    _ => {}
                }
            }
            game.run_stage(&trainer, &mut rng)?;
            if !game.next() {
                break;
            }
        }
        assert_eq!(game.turn(), MAX_TURN);
        assert!(!game.career_failed());
        Ok(())
    }

    #[derive(Clone, Copy, Default)]
    struct ZStats {
        valid: usize,
        min: Option<f64>,
        max: Option<f64>,
        above_cut: usize,
    }

    impl ZStats {
        fn record(&mut self, z: f64, cut: f64) {
            assert!(z.is_finite());
            self.valid += 1;
            self.min = Some(self.min.map_or(z, |v| v.min(z)));
            self.max = Some(self.max.map_or(z, |v| v.max(z)));
            self.above_cut += usize::from(z > cut);
        }
    }

    #[derive(Clone, Copy, Default)]
    struct Counts {
        decisions: usize,
        safe: usize,
        active: usize,
        flips: usize,
        all_z: ZStats,
        safe_z: ZStats,
    }

    struct Audit {
        inner: IslandSearchTrainer,
        counts: Cell<Counts>,
    }

    impl Trainer<IslandGame> for Audit {
        fn select_action(&self, game: &IslandGame, actions: &[Action], rng: &mut StdRng) -> Result<usize> {
            if actions.len() == 1 {
                return self.inner.select_action(game, actions, rng);
            }
            let result = self.inner.decide(game, actions, rng)?;
            let out = result.output;
            let pick = result.risk_pick.context("未收到 D-ARC 裁决")?;
            assert_eq!(pick.index, out.best_action_idx);
            assert!(out.action_results.iter().all(|r| r.count() == 32));
            // 读取实际传给 RACE 的首轮快照，决策提交后的追踪器可能已使用另一候选。
            let context = self
                .inner
                .history
                .0
                .lock()
                .map_err(|_| anyhow!("运气追踪状态不可用"))?
                .previous
                .as_ref()
                .context("缺少首轮运气观测")?
                .context;
            let safe = context.gate.is_safe();
            let flipped = pick.index != result.mean_best_action_idx;
            let config = &self.inner.policy.scope.risk;
            let lambda = umasim::search::objective::risk::effective_lambda(config, context.z_luck, context.gate);
            assert_eq!(pick.lambda, lambda);
            if game.stage() == Stage::Plan.into() {
                assert!(context.gate.scenario_blocked);
                assert_eq!(pick.lambda, 0.0);
                assert!(!flipped);
            }
            assert!(!flipped || pick.lambda > 0.0);
            let mut counts = self.counts.get();
            if let Some(z) = context.z_luck {
                counts.all_z.record(z, config.z_cut);
                if safe {
                    counts.safe_z.record(z, config.z_cut);
                }
            }
            counts.decisions += 1;
            counts.safe += usize::from(safe);
            counts.active += usize::from(pick.lambda > 0.0);
            counts.flips += usize::from(flipped);
            self.counts.set(counts);
            out.actions.get(pick.index).copied().context("搜索结果下标越界")
        }

        fn select_choice(&self, game: &IslandGame, choices: &[Vec<EventChoice>], rng: &mut StdRng) -> Result<usize> {
            self.inner.select_choice(game, choices, rng)
        }

        fn select_event_choice(
            &self,
            game: &IslandGame,
            event: &EventData,
            choices: &[Vec<EventChoice>],
            rng: &mut StdRng,
        ) -> Result<usize> {
            self.inner.select_event_choice(game, event, choices, rng)
        }
    }

    #[test]
    #[ignore = "逐局核对 CLI 的全程 32 次 RACE 预算，Release 覆盖五个种子"]
    fn darc_live_seed_audit() -> Result<()> {
        let dir = testing::data_dir();
        let mut cfg = Config::load_from_data_root(&dir, None)?;
        cfg.sim.trainer = "search".to_owned();
        Data::init(&dir)?;
        let data = Arc::new(IslandData::load(&dir)?);
        let mut island = IslandConfig::load(dir.join(crate::config::SCENARIO_CONFIG_FILE), None)?;
        island.search.search_n = 32;
        island.search.darc_enabled = true;
        let runs = if cfg!(debug_assertions) { 1 } else { 5 };
        let mut active = 0;
        for seed in 1..=runs {
            cfg.sim.seed = seed;
            let mut game = build_game(&cfg, data.clone())?;
            game.configure(&island)?;
            game.set_rule_master(seed);
            let trainer = Audit {
                inner: IslandSearchTrainer::new(island.clone())?,
                counts: Cell::default(),
            };
            game.run_full_game(&trainer, &mut StdRng::seed_from_u64(seed))?;
            let counts = trainer.counts.get();
            active += counts.active;
            let actual = game.uma().calc_score()?;
            let display = |z: Option<f64>| z.map_or_else(|| "NA".to_owned(), |value| format!("{value:.6}"));
            println!(
                "seed={seed} decisions={} gate_safe={} z_cut={} z_valid={} z_min={} z_max={} z_above_cut={} \
                 safe_z_valid={} safe_z_max={} safe_z_above_cut={} lambda_positive={} flips={} official_score={actual}",
                counts.decisions,
                counts.safe,
                island.search.risk.z_cut,
                counts.all_z.valid,
                display(counts.all_z.min),
                display(counts.all_z.max),
                counts.all_z.above_cut,
                counts.safe_z.valid,
                display(counts.safe_z.max),
                counts.safe_z.above_cut,
                counts.active,
                counts.flips
            );
            assert_eq!(game.turn(), MAX_TURN);
            assert!(!game.career_failed());
            assert!(counts.decisions > 0);
        }
        if !cfg!(debug_assertions) {
            assert!(active > 0, "显式开启后种子 1–5 的 D-ARC 风险预算始终为零");
        }
        Ok(())
    }
}

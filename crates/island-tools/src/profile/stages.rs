//! 按单次基策整局或固定根推演汇总。阶段内操作只从所属阶段扣一次。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use island_core::game::StageOperation;
use island_core::{Action, IslandGame, IslandTrainer, Stage};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Serialize;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use super::FixedRoot;

#[derive(Default)]
struct Counter {
    calls: u64,
    inclusive: Duration,
    nested: Duration,
}

impl Counter {
    fn add(&mut self, duration: Duration) {
        self.calls += 1;
        self.inclusive += duration;
    }
}

#[derive(Default)]
struct Timings {
    elapsed: Duration,
    counters: BTreeMap<(Option<&'static str>, &'static str), Counter>,
}

#[derive(Serialize)]
struct Row {
    name: &'static str,
    parent: Option<&'static str>,
    calls: u64,
    inclusive_ns: u128,
    exclusive_ns: u128,
    inclusive_pct: f64,
    exclusive_pct: f64,
}

impl Timings {
    fn time<R>(&mut self, name: &'static str, run: impl FnOnce() -> R) -> R {
        let start = Instant::now();
        let result = run();
        let elapsed = start.elapsed();
        self.counters.entry((None, name)).or_default().add(elapsed);
        result
    }

    fn stage(&mut self, game: &mut IslandGame, trainer: &IslandTrainer, rng: &mut StdRng) -> Result<()> {
        // 回调内只累加固定槽位，各行归并放到阶段计时之后。
        let [mut events, mut list, mut select, mut apply]: [Counter; 4] = Default::default();
        let start = Instant::now();
        let stage = game.profile_stage(trainer, rng, |operation, duration| {
            match operation {
                StageOperation::Event => &mut events,
                StageOperation::ListActions => &mut list,
                StageOperation::SelectAction => &mut select,
                StageOperation::ApplyDecision => &mut apply,
            }
            .add(duration);
        })?;
        let elapsed = start.elapsed();
        let name = match stage {
            Stage::Begin => "Begin",
            Stage::Plan => "Plan",
            Stage::Train => "Train",
            Stage::End => "End",
            Stage::CheckPoint => "CheckPoint",
            Stage::Review => "Review",
        };
        let parent = self.counters.entry((None, name)).or_default();
        parent.add(elapsed);
        parent.nested += events.inclusive + list.inclusive + select.inclusive + apply.inclusive;
        for (operation, count) in [
            ("Event", events),
            ("list_actions", list),
            ("select_action", select),
            ("apply_decision", apply),
        ] {
            if count.calls > 0 {
                let child = self.counters.entry((Some(name), operation)).or_default();
                child.calls += count.calls;
                child.inclusive += count.inclusive;
            }
        }
        Ok(())
    }

    fn rows(mut self, repeat: u32) -> Result<Vec<Row>> {
        let recorded: Duration = self
            .counters
            .iter()
            .filter(|((parent, _), _)| parent.is_none())
            .map(|(_, count)| count.inclusive)
            .sum();
        let other = self.elapsed.checked_sub(recorded).context("阶段合计超过总耗时")?;
        let overhead = self.counters.entry((None, "other")).or_default();
        overhead.calls = u64::from(repeat);
        overhead.inclusive = other;
        let total = self.elapsed.as_secs_f64();
        ensure!(total > 0.0, "计时分辨率不足");
        self.counters
            .into_iter()
            .map(|((parent, name), count)| {
                let exclusive = count.inclusive.checked_sub(count.nested).context("子项耗时超过阶段")?;
                Ok(Row {
                    name,
                    parent,
                    calls: count.calls,
                    inclusive_ns: count.inclusive.as_nanos(),
                    exclusive_ns: exclusive.as_nanos(),
                    inclusive_pct: 100.0 * count.inclusive.as_secs_f64() / total,
                    exclusive_pct: 100.0 * exclusive.as_secs_f64() / total,
                })
            })
            .collect()
    }
}

#[derive(PartialEq, Serialize)]
struct Terminal {
    turn: i32,
    five_status: [i32; 5],
    total_pt: i32,
    career_failed: bool,
    official_score: i32,
    search_score: Option<f64>,
}

#[derive(Serialize)]
struct Sample {
    seed: u64,
    elapsed_ns: u128,
    mean_ns: f64,
    terminal: Terminal,
    rows: Vec<Row>,
}

fn sample(root: &FixedRoot, repeat: u32, action: Option<&Action>) -> Result<Sample> {
    let seed = if action.is_some() {
        root.rollout_seed()
    } else {
        root.seed
    };
    let config = &root.config;
    let trainer = IslandTrainer::new(config.clone());
    let mut timings = Timings::default();
    let mut expected = None;
    for _ in 0..repeat {
        let mut rng = StdRng::seed_from_u64(seed);
        // 整局从已注入规则流的开局开始。推演从分支克隆开始，根动作不再枚举和决策。
        let mut game;
        let start;
        if let Some(action) = action {
            start = Instant::now();
            game = timings.time("rollout_branch", || root.game.fork_for_rollout(seed));
            timings.time("apply_root_action", || {
                game.apply_root_action(action, &mut rng)?;
                game.finish_root_stage(action, &trainer, &mut rng)
            })?;
        } else {
            game = root.initial.clone();
            start = Instant::now();
            timings.stage(&mut game, &trainer, &mut rng)?;
        }
        while timings.time("next", || game.next()) {
            timings.stage(&mut game, &trainer, &mut rng)?;
        }
        let terminal = timings.time("terminal", || -> Result<_> {
            game.on_simulation_end(&trainer, &mut rng)?;
            let rate = config.search.pt_favor_rate.unwrap_or(config.trainer.pt_favor_rate);
            Ok(Terminal {
                turn: game.turn() + 1,
                five_status: game.uma().five_status,
                total_pt: game.uma().total_pt()?,
                career_failed: game.career_failed(),
                official_score: game.uma().calc_score()?,
                search_score: action.map(|_| game.search_score(rate)).transpose()?,
            })
        })?;
        timings.elapsed += start.elapsed();
        if let Some((previous, decision, result)) = &expected {
            ensure!(
                previous == &game && decision == &rng && result == &terminal,
                "同种子重复推演的终局或决策流不一致"
            );
        } else {
            expected = Some((game, rng, terminal));
        }
    }
    let (_, _, terminal) = expected.context("重复次数必须为正")?;
    Ok(Sample {
        seed,
        elapsed_ns: timings.elapsed.as_nanos(),
        mean_ns: timings.elapsed.as_nanos() as f64 / f64::from(repeat),
        terminal,
        rows: timings.rows(repeat)?,
    })
}

#[derive(Serialize)]
struct Report {
    full_game: Sample,
    rollout: Sample,
}

/// 计时固定种子的基策整局和同一根动作的单分支推演。
pub(super) fn measure(root: &FixedRoot, repeat: u32) -> Result<impl Serialize> {
    let action = root.actions.get(root.selected).context("固定根动作下标越界")?;
    Ok(Report {
        full_game: sample(root, repeat, None)?,
        rollout: sample(root, repeat, Some(action))?,
    })
}

#[cfg(test)]
mod tests {
    use umasim::search::{FlatSearch, SearchConfig};

    use super::*;
    use crate::bench::Fixture;
    use crate::profile::Options;

    #[test]
    fn costs_balance_and_terminals_match_engine_drivers() -> Result<()> {
        let opts = Options::parse("profile-stages", &[])?;
        let mut fixture = Fixture::load(&island_core::testing::repo_root(), &opts.profile, opts.search_n)?;
        let pt_favor_rate = 1.03;
        fixture.config.search.pt_favor_rate = Some(pt_favor_rate);
        let root = FixedRoot::reach(fixture.game, fixture.config, &opts)?;
        let action = root.actions.get(root.selected).context("缺少根动作")?;
        let full = sample(&root, 2, None)?;
        let branch = sample(&root, 2, Some(action))?;
        for run in [&full, &branch] {
            assert_eq!(run.rows.iter().map(|r| r.exclusive_ns).sum::<u128>(), run.elapsed_ns);
            assert!(run.rows.iter().any(|r| r.name == "Event" && r.parent.is_some()));
            for row in run.rows.iter().filter(|r| r.parent.is_none()) {
                let nested: u128 = run
                    .rows
                    .iter()
                    .filter(|r| r.parent == Some(row.name))
                    .map(|r| r.inclusive_ns)
                    .sum();
                assert_eq!(row.inclusive_ns, row.exclusive_ns + nested);
            }
        }
        assert!(branch.rows.iter().any(|r| r.name == "rollout_branch" && r.calls == 2));
        let trainer = IslandTrainer::new(root.config.clone());
        let mut game = root.initial.clone();
        game.run_full_game(&trainer, &mut StdRng::seed_from_u64(full.seed))?;
        assert_eq!(full.terminal.five_status, game.uma().five_status);
        assert_eq!(full.terminal.official_score, game.uma().calc_score()?);
        let settings = SearchConfig {
            pt_favor_rate,
            ..SearchConfig::default()
        };
        let search = FlatSearch::<IslandGame>::new(settings).with_rollout_trainer(trainer);
        let score = search.simulate_common(&root.game, action, branch.seed)?;
        assert_eq!(branch.terminal.search_score, Some(score));
        Ok(())
    }
}

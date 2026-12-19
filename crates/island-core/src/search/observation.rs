//! 按内核分别接收引擎探针。整局只保留计数来源，单根另取两个阶段的原序输出。

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use umasim::game::Game;
use umasim::search::{SearchOutput, SearchProbe};

use super::{IslandSearchTrainer, IslandTerminalStats};
use crate::{Action, IslandConfig, IslandGame};

type Output = SearchOutput<usize, IslandTerminalStats>;

/// 关闭 D-ARC 的单局观测器。粗筛和精搜各用一个独立的引擎探针。
pub struct ObservedSearch {
    trainer: IslandSearchTrainer,
    coarse: Channel,
    fine: Channel,
}

/// 粗筛和精搜的累计成本。节省率以进入各自内核的候选数乘每候选预算为分母。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchTotals {
    #[serde(flatten)]
    total: Cost,
    coarse: Cost,
    fine: Cost,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Cost {
    calls: u64,
    candidates: u64,
    eliminated: u64,
    elimination_rate: Option<f64>,
    budget: u64,
    planned: u64,
    succeeded: u64,
    failed: u64,
    saving_rate: Option<f64>,
}

impl Cost {
    fn add(&mut self, other: &Self) -> Result<()> {
        let sum = |a: u64, b: u64| a.checked_add(b).context("搜索计数溢出");
        self.calls = sum(self.calls, other.calls)?;
        self.candidates = sum(self.candidates, other.candidates)?;
        self.eliminated = sum(self.eliminated, other.eliminated)?;
        self.budget = sum(self.budget, other.budget)?;
        self.planned = sum(self.planned, other.planned)?;
        self.succeeded = sum(self.succeeded, other.succeeded)?;
        self.failed = sum(self.failed, other.failed)?;
        self.elimination_rate = (self.candidates > 0).then(|| self.eliminated as f64 / self.candidates as f64);
        self.saving_rate = (self.budget > 0).then(|| (self.budget - self.planned) as f64 / self.budget as f64);
        Ok(())
    }

    fn count(probes: &[SearchProbe], n: usize) -> Result<Self> {
        let mut cost = Self::default();
        for p in probes {
            let survivors = p.sh_rounds.last().context("RACE 缺少存活集")?;
            ensure!(
                !survivors.is_empty()
                    && survivors.len() <= p.candidates
                    && survivors.contains(&p.best_action_idx)
                    && p.planned.len() == p.candidates
                    && p.succeeded.len() == p.candidates
                    && p.failed.len() == p.candidates,
                "搜索探针与候选不匹配"
            );
            for ((&actual, &ok), &failed) in p.planned.iter().zip(&p.succeeded).zip(&p.failed) {
                ensure!(actual <= n && ok.checked_add(failed) == Some(actual), "推演计数不符");
            }
            let budget = n.checked_mul(p.candidates).context("搜索预算溢出")?;
            cost.add(&Self {
                calls: 1,
                candidates: p.candidates as u64,
                eliminated: (p.candidates - survivors.len()) as u64,
                budget: budget as u64,
                planned: p.total_planned() as u64,
                succeeded: p.total_succeeded() as u64,
                failed: p.total_failed() as u64,
                ..Self::default()
            })?;
        }
        Ok(cost)
    }
}

impl SearchTotals {
    /// 返回粗筛和精搜成功完成的推演总数，包含合法的生涯失败终局。
    pub fn succeeded(&self) -> u64 {
        self.total.succeeded
    }
}

/// 单根决策的动作、成本和两次可能的 RACE 结果。单候选直取时两项均为空。
pub struct RootSample {
    /// 实际中选的原动作下标。
    pub selected: usize,
    /// 从选择入口到返回下标的墙钟时间，不含建局、枚举和报表整理。
    pub elapsed: Duration,
    /// 本根两个内核的总成本。
    pub totals: SearchTotals,
    /// 执行建设限宽时的粗筛结果。
    pub coarse: Option<RaceSample>,
    /// 多候选决策的精搜结果。
    pub fine: Option<RaceSample>,
}

/// 一次 RACE 的内核记录和搜索结果。
pub struct RaceSample {
    /// 存活集和头名使用内核局部下标。
    pub probe: SearchProbe,
    /// actions 按局部下标映射回原动作下标，结果按同序排列。
    pub output: SearchOutput<usize, IslandTerminalStats>,
}

struct Channel {
    sink: Arc<Mutex<Vec<SearchProbe>>>,
    per_candidate: usize,
}

impl Channel {
    fn new(per_candidate: usize) -> Result<Self> {
        ensure!(u32::try_from(per_candidate).is_ok(), "每候选预算超出引擎计数范围");
        Ok(Self {
            sink: Arc::default(),
            per_candidate,
        })
    }

    fn records(&self) -> Result<MutexGuard<'_, Vec<SearchProbe>>> {
        self.sink.lock().map_err(|_| anyhow!("搜索探针锁不可用"))
    }

    fn cost(&self) -> Result<Cost> {
        Cost::count(&self.records()?, self.per_candidate)
    }

    fn single(&self, output: Option<Output>) -> Result<Option<RaceSample>> {
        let mut entries = self.records()?;
        ensure!(entries.len() == usize::from(output.is_some()), "单根探针条数不符");
        Ok(entries
            .pop()
            .zip(output)
            .map(|(probe, output)| RaceSample { probe, output }))
    }
}

impl ObservedSearch {
    fn new(config: IslandConfig) -> Result<Self> {
        ensure!(!config.search.darc_enabled, "搜索观测要求关闭 D-ARC");
        let coarse = Channel::new(config.search.plan_coarse_n)?;
        let fine = Channel::new(config.search.search_n)?;
        let trainer = IslandSearchTrainer::build(config, |mut policy| {
            policy.coarse = policy.coarse.with_probe(coarse.sink.clone());
            policy.search = policy.search.with_probe(fine.sink.clone());
            policy
        })?;
        Ok(Self { trainer, coarse, fine })
    }

    fn totals(&self) -> Result<SearchTotals> {
        let coarse = self.coarse.cost()?;
        let fine = self.fine.cost()?;
        let mut total = coarse.clone();
        total.add(&fine)?;
        Ok(SearchTotals { total, coarse, fine })
    }

    /// 用独立训练员完成已注入规则主种子的整局，汇总所有粗筛和精搜成本。
    pub fn run_game(config: IslandConfig, game: &mut IslandGame, rng: &mut StdRng) -> Result<SearchTotals> {
        let observed = Self::new(config)?;
        game.run_full_game(&observed.trainer, rng)?;
        observed.totals()
    }

    /// 在给定动作表上执行一次生产决策，按原下标保留候选。决策流由调用方提供。
    pub fn sample_root(
        config: IslandConfig,
        game: &IslandGame,
        actions: &[Action],
        rng: &mut StdRng,
    ) -> Result<RootSample> {
        let observed = Self::new(config)?;
        let (mut coarse, mut fine) = (None, None);
        let start = Instant::now();
        let selected = observed
            .trainer
            .choose(game, actions, rng, |out| coarse = Some(out), |out| fine = Some(out))?;
        Ok(RootSample {
            selected,
            elapsed: start.elapsed(),
            totals: observed.totals()?,
            coarse: observed.coarse.single(coarse)?,
            fine: observed.fine.single(fine)?,
        })
    }
}

#[cfg(test)]
#[test]
fn sole_survivor_shortfall_counts_as_savings_but_not_elimination() -> Result<()> {
    use rand::SeedableRng;
    use umasim::search::{FlatSearch, NoTerminal, RolloutOutcome, SearchConfig};

    let game = crate::game::test_game()?;
    let mut rng = StdRng::seed_from_u64(33);
    for budget in [32, 64, 128, 256] {
        let channel = Channel::new(budget)?;
        let config = SearchConfig::default().with_search_n(budget);
        let kernel = FlatSearch::<IslandGame>::new(config).with_probe(channel.sink.clone());
        let race = kernel.sample_race_first(&game, 2, &mut rng, |_, i, _| {
            Ok(RolloutOutcome {
                score: i as f64,
                terminal: NoTerminal,
            })
        })?;
        assert_eq!(race.finish(None)?.output.best_action_idx, 1);
        let cost = channel.cost()?;
        assert_eq!(cost.budget, (2 * budget) as u64);
        assert_eq!(cost.planned, (2 * budget.min(64)) as u64);
        assert_eq!(cost.eliminated, u64::from(budget > 64));
        assert_eq!(cost.saving_rate, Some(1.0 - budget.min(64) as f64 / budget as f64));
    }
    Ok(())
}

//! 重放同一基策决策根。内核和外层墙钟独立报告，重复测量逐字段核对非计时结果。

use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use island_core::Action;
use island_core::search::{ObservedSearch, RaceSample, RootSample, SearchTotals};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Serialize;
use umasim::search::TerminalStats;

use super::FixedRoot;

#[derive(Serialize, PartialEq)]
struct TerminalBits {
    count: u32,
    sum: u64,
    sum_sq: u64,
    mean: u64,
    stdev: u64,
}

#[derive(Serialize, PartialEq)]
struct Candidate {
    original_index: usize,
    action: String,
    planned: usize,
    succeeded: usize,
    failed: usize,
    mean: f64,
    mean_bits: u64,
    terminal_bits: BTreeMap<&'static str, TerminalBits>,
}

#[derive(Serialize, PartialEq)]
struct Pass {
    per_candidate_budget: usize,
    candidates: Vec<Candidate>,
    sh_rounds: Vec<Vec<usize>>,
    best_original_index: usize,
    sole_survivor_below_budget: bool,
}

impl Pass {
    fn from_sample(sample: RaceSample, actions: &[Action], budget: usize) -> Result<Self> {
        let RaceSample { probe, output } = sample;
        let n = probe.candidates;
        ensure!(
            output.actions.len() == n
                && output.action_results.len() == n
                && output.terminal_results.len() == n
                && output.best_action_idx == probe.best_action_idx,
            "候选、评分和探针不一致"
        );
        let original = |&i: &usize| output.actions.get(i).copied().context("存活候选下标越界");
        let sh_rounds = probe
            .sh_rounds
            .iter()
            .map(|alive| alive.iter().map(original).collect())
            .collect::<Result<Vec<Vec<_>>>>()?;
        let best_original_index = original(&probe.best_action_idx)?;
        let mut candidates = Vec::with_capacity(n);
        for (i, &original_index) in output.actions.iter().enumerate() {
            let score = output.action_results.get(i).context("缺少候选评分")?;
            let stats = output.terminal_results.get(i).context("缺少终局统计")?;
            let succeeded = *probe.succeeded.get(i).context("缺少成功次数")?;
            ensure!(score.count() as usize == succeeded, "成功次数与评分样本数不一致");
            let mut terminal_bits = BTreeMap::new();
            stats.visit(&mut |metric| {
                let m = metric.result;
                terminal_bits.insert(
                    metric.key,
                    TerminalBits {
                        count: m.count(),
                        sum: m.sum.to_bits(),
                        sum_sq: m.sum_sq.to_bits(),
                        mean: m.mean().to_bits(),
                        stdev: m.stdev().to_bits(),
                    },
                );
            });
            ensure!(
                terminal_bits.values().all(|m| m.count == score.count()),
                "评分和终局样本数不一致"
            );
            candidates.push(Candidate {
                original_index,
                action: actions.get(original_index).context("原动作下标越界")?.to_string(),
                planned: *probe.planned.get(i).context("缺少采样次数")?,
                succeeded,
                failed: *probe.failed.get(i).context("缺少失败次数")?,
                mean: score.mean(),
                mean_bits: score.mean().to_bits(),
                terminal_bits,
            });
        }
        let winner = candidates.get(probe.best_action_idx).context("内核中选下标越界")?;
        let sole_survivor_below_budget = sh_rounds.last().is_some_and(|s| s.len() == 1) && winner.planned < budget;
        Ok(Self {
            per_candidate_budget: budget,
            candidates,
            sh_rounds,
            best_original_index,
            sole_survivor_below_budget,
        })
    }
}

#[derive(Serialize, PartialEq)]
struct Decision {
    selected: usize,
    action: String,
    totals: SearchTotals,
    coarse: Option<Pass>,
    fine: Option<Pass>,
}

#[derive(Serialize)]
struct Timing {
    elapsed_ns: u128,
    kernel_ns: u128,
    coarse_ns: u128,
    fine_ns: u128,
    ns_per_rollout: Option<f64>,
    kernel_ns_per_rollout: Option<f64>,
}

impl Timing {
    fn of(sample: &RootSample) -> Self {
        let elapsed_ns = sample.elapsed.as_nanos();
        let kernel = |pass: &RaceSample| pass.probe.elapsed.as_nanos();
        let coarse_ns = sample.coarse.as_ref().map_or(0, kernel);
        let fine_ns = sample.fine.as_ref().map_or(0, kernel);
        let kernel_ns = coarse_ns + fine_ns;
        let n = sample.totals.succeeded();
        let per_rollout = |ns: u128| (n > 0).then(|| ns as f64 / n as f64);
        Self {
            elapsed_ns,
            kernel_ns,
            coarse_ns,
            fine_ns,
            ns_per_rollout: per_rollout(elapsed_ns),
            kernel_ns_per_rollout: per_rollout(kernel_ns),
        }
    }
}

#[derive(Serialize)]
struct Report {
    #[serde(flatten)]
    decision: Decision,
    timings: Vec<Timing>,
}

pub(super) fn measure(root: &FixedRoot, repeat: u32) -> Result<impl Serialize> {
    let mut decision = None;
    let mut timings = Vec::new();
    let scope = &root.config.search;
    for i in 1..=repeat {
        let mut rng = StdRng::seed_from_u64(root.seed);
        let sample = ObservedSearch::sample_root(root.config.clone(), &root.game, &root.actions, &mut rng)?;
        timings.push(Timing::of(&sample));
        let pass = |sample, budget| Pass::from_sample(sample, &root.actions, budget);
        let current = Decision {
            selected: sample.selected,
            action: root.actions.get(sample.selected).context("决策下标越界")?.to_string(),
            totals: sample.totals,
            coarse: sample.coarse.map(|s| pass(s, scope.plan_coarse_n)).transpose()?,
            fine: sample.fine.map(|s| pass(s, scope.search_n)).transpose()?,
        };
        if let Some(first) = &decision {
            ensure!(first == &current, "第 {i} 次重放的候选、位置、计数或统计不一致");
        } else {
            decision = Some(current);
        }
    }
    Ok(Report {
        decision: decision.context("重复次数必须为正")?,
        timings,
    })
}

#[cfg(test)]
#[test]
fn repeated_plan_keeps_original_indices_and_terminal_bits() -> Result<()> {
    use island_core::testing;

    use super::{Fixture, Options};

    let args = ["--turn", "3", "--stage", "plan", "--search-n", "2"].map(String::from);
    let opts = Options::parse("profile-root", &args)?;
    let mut fixture = Fixture::load(&testing::repo_root(), &opts.profile, opts.search_n)?;
    fixture.config.search.plan_coarse_keep = 2;
    fixture.config.search.plan_coarse_n = 1;
    let root = FixedRoot::reach(fixture.game, fixture.config, &opts)?;
    let report = serde_json::to_value(measure(&root, 2)?)?;
    assert_eq!(report["timings"].as_array().context("缺少耗时")?.len(), 2);
    assert_eq!(report["totals"]["planned"], 8);
    assert_eq!(report["selected"], report["fine"]["best_original_index"]);
    for pass in ["coarse", "fine"] {
        let candidates = report[pass]["candidates"].as_array().context("缺少候选")?;
        for (local, candidate) in candidates.iter().enumerate() {
            let index = candidate["original_index"].as_u64().context("缺少原下标")? as usize;
            assert_eq!(report[pass]["sh_rounds"][0][local], index);
            let action = root.actions.get(index).context("原下标越界")?;
            assert_eq!(candidate["action"], action.to_string());
            assert_eq!(candidate["terminal_bits"]["pt"]["count"], candidate["planned"]);
            let mean = candidate["mean"].as_f64().context("缺少均分")?;
            assert_eq!(candidate["mean_bits"], mean.to_bits());
        }
    }
    Ok(())
}

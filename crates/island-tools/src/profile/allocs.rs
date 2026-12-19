//! 工具专用进程计数。单线程样本先行，最后才可选启动并行 RACE。
//! bytes 是申请量，realloc 计新尺寸，不扣释放，不代表存活内存或峰值。

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use anyhow::{Context, Result, ensure};
use island_core::search::{IslandTerminal, ObservedSearch};
use island_core::{Action, IslandGame, IslandSearchTrainer, IslandTrainer, IslandValue};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::Serialize;
use umasim::game::{Game, Trainer};
use umasim::search::{FlatSearch, SearchConfig};

use super::{FixedRoot, Limits};

struct CountingSystem;

#[global_allocator]
static SYSTEM: CountingSystem = CountingSystem;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static REALLOCS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

fn record(counter: &AtomicU64, bytes: usize, ptr: *mut u8) -> *mut u8 {
    if !ptr.is_null() {
        counter.fetch_add(1, Relaxed);
        BYTES.fetch_add(bytes as u64, Relaxed);
    }
    ptr
}

// SAFETY: 全部请求原样转发给 System，返回其原始指针。原子计数不分配、不解引用、不展开栈。
unsafe impl GlobalAlloc for CountingSystem {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: 沿用调用方保证有效的布局。
        record(&ALLOCS, layout.size(), unsafe { System.alloc(layout) })
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: 沿用调用方保证有效的布局，清零由 System 完成。
        record(&ALLOCS, layout.size(), unsafe { System.alloc_zeroed(layout) })
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: 旧指针由 System 分配，旧布局和新尺寸的约束不变。
        record(&REALLOCS, size, unsafe { System.realloc(ptr, layout, size) })
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: 旧指针及其布局直接交还同一分配器。
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[derive(Serialize)]
struct Counts {
    allocs: u64,
    reallocs: u64,
    bytes: u64,
}

impl Counts {
    fn calls(&self) -> u64 {
        self.allocs + self.reallocs
    }
}

// 仅在一次操作前后读取快照。并行根在返回前完成工作，计入全部工作线程的开销。
fn count<T>(run: impl FnOnce() -> Result<T>) -> Result<(Counts, T)> {
    let allocs = ALLOCS.load(Relaxed);
    let reallocs = REALLOCS.load(Relaxed);
    let bytes = BYTES.load(Relaxed);
    let result = black_box(run()?);
    let counts = Counts {
        allocs: ALLOCS.load(Relaxed).wrapping_sub(allocs),
        reallocs: REALLOCS.load(Relaxed).wrapping_sub(reallocs),
        bytes: BYTES.load(Relaxed).wrapping_sub(bytes),
    };
    Ok((counts, result))
}

#[derive(Serialize)]
struct Preview {
    index: usize,
    action: String,
    counts: Counts,
}

#[derive(Serialize)]
struct Search {
    selected: usize,
    total: Counts,
    succeeded: u64,
    calls_per_success: Option<f64>,
    bytes_per_success: Option<f64>,
}

fn search(root: &FixedRoot) -> Result<Search> {
    // 在计数区外预热工作线程并取得实际推演数。同一局面、候选和决策流重跑无探针的生产搜索。
    let mut rng = StdRng::seed_from_u64(root.seed);
    let sample = ObservedSearch::sample_root(root.config.clone(), &root.game, &root.actions, &mut rng.clone())?;
    let expected = sample.selected;
    let succeeded = sample.totals.succeeded();
    let trainer = IslandSearchTrainer::new(root.config.clone())?;
    let (total, selected) = count(|| trainer.select_action(&root.game, &root.actions, &mut rng))?;
    ensure!(selected == expected, "搜索探针与生产搜索中选动作不一致");
    Ok(Search {
        selected,
        calls_per_success: (succeeded > 0).then(|| total.calls() as f64 / succeeded as f64),
        bytes_per_success: (succeeded > 0).then(|| total.bytes as f64 / succeeded as f64),
        total,
        succeeded,
    })
}

#[derive(Serialize)]
pub(super) struct Sample<'a> {
    rollout_seed: u64,
    rollout_score: f64,
    rollout: Counts,
    clone: Counts,
    list_actions: Counts,
    action_board: Counts,
    training_preview: Vec<Preview>,
    select_action: Counts,
    search: Option<Search>,
    limits: &'a Limits,
}

impl Sample<'_> {
    pub(super) fn check(&self) -> Result<()> {
        let check = |name: &str, value: u64, limit: Option<u64>| -> Result<()> {
            if let Some(limit) = limit {
                ensure!(value <= limit, "{name} 超限，实测 {value}，上限 {limit}");
            }
            Ok(())
        };
        check("单次推演分配次数", self.rollout.calls(), self.limits.max_rollout_allocs)?;
        check("单次推演申请字节", self.rollout.bytes, self.limits.max_rollout_bytes)?;
        if self.limits.max_preview_allocs.is_some() {
            ensure!(!self.training_preview.is_empty(), "当前决策点没有可检查的训练预览");
            for item in &self.training_preview {
                check(&item.action, item.counts.calls(), self.limits.max_preview_allocs)?;
            }
        }
        Ok(())
    }
}

pub(super) fn measure<'a>(root: &FixedRoot, with_search: bool, limits: &'a Limits) -> Result<Sample<'a>> {
    let game = &root.game;
    let action = root.actions.get(root.selected).context("基策下标越界")?;
    let config = &root.config;
    let trainer = IslandTrainer::new(config.clone());
    let value = IslandValue::new(config.trainer);
    let engine = FlatSearch::<IslandGame>::new(SearchConfig {
        max_depth: 0,
        pt_favor_rate: config.search.pt_favor_rate.unwrap_or(config.trainer.pt_favor_rate),
        ..SearchConfig::default()
    })
    .with_rollout_trainer(trainer.clone())
    .with_strict_rollout(true);
    let seed = root.rollout_seed();
    let simulate = || IslandTerminal::simulate(&engine, game, action, seed);
    let warm = simulate()?;
    let (rollout, outcome) = count(simulate)?;
    ensure!(warm.score == outcome.score, "同种子推演与预热评分不一致");
    let clone = count(|| Ok(game.clone()))?.0;
    let list_actions = count(|| game.list_actions())?.0;
    let action_board = count(|| value.prepare_actions(game))?.0;
    let mut training_preview = Vec::new();
    for (index, action) in root.actions.iter().enumerate() {
        if matches!(action, Action::Train(_) | Action::IslandTrain) {
            training_preview.push(Preview {
                index,
                action: action.to_string(),
                counts: count(|| game.training_preview(action))?.0,
            });
        }
    }
    let mut rng = StdRng::seed_from_u64(root.seed);
    let (select_action, selected) = count(|| trainer.select_action(game, &root.actions, &mut rng))?;
    ensure!(selected == root.selected, "基策重复决策不一致");
    Ok(Sample {
        rollout_seed: seed,
        rollout_score: outcome.score,
        rollout,
        clone,
        list_actions,
        action_board,
        training_preview,
        select_action,
        search: with_search.then(|| search(root)).transpose()?,
        limits,
    })
}

#[cfg(test)]
mod tests {
    use island_core::testing;

    use super::super::{Fixture, Options};
    use super::*;

    #[test]
    fn process_counts_include_growth_and_full_requested_sizes() -> Result<()> {
        // 测试进程里可能有并发测试，其他线程只能增加计数。
        let (counts, data) = count(|| {
            let mut data = black_box(vec![0_u8; 8]);
            data.reserve_exact(16);
            Ok(data)
        })?;
        assert!(counts.allocs >= 1 && counts.reallocs >= 1);
        assert!(counts.bytes >= 8 + data.capacity() as u64);
        Ok(())
    }

    #[test]
    fn limits_apply_to_one_rollout_and_each_legal_training() -> Result<()> {
        let opts = Options::parse("profile-allocs", &[])?;
        let fixture = Fixture::load(&testing::repo_root(), &opts.profile, None)?;
        let root = FixedRoot::reach(fixture.game, fixture.config, &opts)?;
        let limits = Limits {
            max_rollout_allocs: Some(2),
            max_rollout_bytes: Some(42),
            max_preview_allocs: Some(0),
        };
        let mut sample = measure(&root, false, &limits)?;
        assert!(sample.check().is_err());
        assert!(sample.rollout_score.is_finite());
        assert_eq!(sample.training_preview.len(), 5);
        assert!(sample.search.is_none());
        sample.rollout = Counts {
            allocs: 1,
            reallocs: 1,
            bytes: 42,
        };
        for item in &mut sample.training_preview {
            item.counts.allocs = 0;
            item.counts.reallocs = 0;
        }
        sample.check()?;
        sample.rollout.bytes += 1;
        assert!(sample.check().is_err());
        sample.rollout.bytes -= 1;
        sample.rollout.reallocs += 1;
        assert!(sample.check().is_err());
        sample.rollout.reallocs -= 1;
        sample.training_preview.last_mut().context("没有预览")?.counts.reallocs = 1;
        assert!(sample.check().is_err());
        sample.training_preview.clear();
        assert!(sample.check().is_err());
        Ok(())
    }
}

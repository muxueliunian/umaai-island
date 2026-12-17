//! 搜索接入示例：引擎 `FlatSearch` + 默认 `Race` 分配
//!
//! 剧本只提供两件事：`list_actions` 给出候选、`FlatSearchGame` 实现告诉内核怎么
//! 建分支 / 执行根动作；采样次数、CRN 配对与显著性淘汰都在引擎。
//!
//! 搜索分支不能使用真实对局的未来结果。缺少所需事件或赛果时，示例直接返回错误。
//!
//! 纪律：不要把搜索塞进 `Game` 契约；`apply_root_action` 必须与 `run_stage` 内的
//! 动作结算逐字一致（见仓根 `ARCHITECTURE.md` §5）。

use anyhow::{Result, anyhow};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::search::{FlatSearch, NoTerminal, SearchConfig, SearchOutput};

use crate::game::{Action, IslandGame};

/// 一次最小搜索的结果（示例只暴露决策所需的最小面）
#[derive(Debug, Clone, PartialEq)]
pub struct SearchExample {
    /// 中选动作
    pub best_action: Action,
    /// 中选动作在 `list_actions` 里的下标
    pub best_idx: usize,
    /// 各候选的 rollout 样本数（与候选逐项对齐）
    pub candidate_n: Vec<usize>,
    /// 各候选的算术平均分（与候选逐项对齐）
    pub candidate_means: Vec<f64>,
}

/// 在给定局面上跑一次搜索（[`SearchConfig::scheme`] 缺省即 `Race`）
///
/// seed 只初始化搜索决策流。分支缺少已知结算时向上返回错误，不计入样本。
/// 调用不改变传入局面。
pub fn search_example(game: &IslandGame, config: SearchConfig, seed: u64) -> Result<SearchExample> {
    let actions = game.list_actions()?;
    let mut rng = StdRng::seed_from_u64(seed);
    let out =
        FlatSearch::<IslandGame>::new(config)
            .with_strict_rollout(true)
            .search(game, &actions, &mut rng, |_| NoTerminal)?;
    summarize(out)
}

fn summarize(out: SearchOutput<Action>) -> Result<SearchExample> {
    let best_action = out
        .actions
        .get(out.best_action_idx)
        .cloned()
        .ok_or_else(|| anyhow!("搜索输出下标越界: {}", out.best_action_idx))?;
    Ok(SearchExample {
        best_action,
        best_idx: out.best_action_idx,
        candidate_n: out.action_results.iter().map(|r| r.count() as usize).collect(),
        candidate_means: out.action_results.iter().map(|r| r.mean()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use umaai::Config;

    use super::*;
    use crate::testing;
    use crate::{FixedEvent, IslandData, KnownEvents, build_game};

    /// Race 搜索返回与候选对齐的统计
    #[test]
    fn race_search_returns_aligned_stats() -> Result<()> {
        let dir = testing::data_dir();
        umaai_core::Data::init(&dir)?;
        let cfg = Config::load_from_data_root(&dir, None)?;
        let data = Arc::new(IslandData::load(testing::data_dir())?);
        let mut game = build_game(&cfg, data)?;
        game.set_rule_master(cfg.sim.seed);
        game.settle_events(
            1,
            KnownEvents::Begin {
                fixed: Some(FixedEvent::Debut),
                events: Vec::new(),
            },
        )?;
        assert!(game.next());
        let search_cfg = SearchConfig {
            search_n: 8,
            ..SearchConfig::default()
        };
        let before = game.clone();
        // 只检验候选与统计的对应。分数是显式测试值，不运行缺少未来实录的完整对局。
        let stats = |game: &IslandGame| -> Result<SearchExample> {
            let actions = game.list_actions()?;
            let out = FlatSearch::<IslandGame>::new(search_cfg.clone())
                .with_strict_rollout(true)
                .search_with(game, &actions, &mut StdRng::seed_from_u64(7), |_, action, _| {
                    let index = actions
                        .iter()
                        .position(|a| a == action)
                        .ok_or_else(|| anyhow!("候选缺失"))?;
                    Ok(index as f64)
                })?;
            summarize(out)
        };
        let example = stats(&game)?;
        assert_eq!(game, before);
        game.set_rule_master(cfg.sim.seed.wrapping_add(1));
        assert_eq!(example, stats(&game)?);
        assert_eq!(
            example.candidate_n.len(),
            example.candidate_means.len(),
            "候选统计逐项对齐"
        );
        assert!(example.candidate_n.iter().all(|n| *n <= 8), "每候选不超过 search_n");
        assert!(example.best_idx < example.candidate_means.len(), "中选下标落在候选内");
        Ok(())
    }
}

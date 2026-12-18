//! 搜索与主局共享动作结算，分支只替换未揭示的随机流和后续建设策略。

use anyhow::{Context, Result, ensure};
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use crate::{IslandGame, IslandTrainer};

impl FlatSearchGame for IslandGame {
    type RolloutTrainer = IslandTrainer;

    const SUPPORTS_TRUNCATED_LEAF: bool = false;

    fn default_rollout_trainer() -> Self::RolloutTrainer {
        IslandTrainer::default()
    }

    fn apply_root_action(&mut self, action: &Self::Action, _decision: &mut StdRng) -> Result<()> {
        self.apply_decision(action)
    }

    fn fork_for_rollout(&self, rollout_seed: u64) -> Self {
        self.rollout_branch(rollout_seed)
    }

    /// 未完成育成的分支固定计负五万分。正常终局只对已折算的技能分量施加一次偏好。
    fn search_score(&self, pt_favor_rate: f64) -> Result<f64> {
        if self.career_failed() {
            return Ok(-50_000.0);
        }
        ensure!(
            pt_favor_rate.is_finite() && pt_favor_rate > 0.0,
            "技能 Pt 偏好必须为有限正数"
        );
        let parts = self.uma().score_parts()?;
        let pt = (parts.pt as f32 * pt_favor_rate as f32) as i32;
        let score = parts
            .skill
            .checked_add(pt)
            .and_then(|value| value.checked_add(parts.five_status.iter().sum()))
            .context("技能 Pt 偏好过大，搜索评分溢出")?;
        Ok(f64::from(score))
    }
}

//! 样例训练员（`IslandTrainer`）
//!
//! 只演示「训练员落在 core」的接线：按剧本配置的 `sample_order` 轮转选训练，事件选项取首项。
//! 真实剧本在这里替换为自己的手写策略 / 搜索训练员；动作与决策的随机纪律由引擎契约约束。

use anyhow::{Result, anyhow};
use rand::rngs::StdRng;
use umaai_core::gamedata::EventChoice;
use umasim::game::{Game, Trainer};

use crate::IslandConfig;
use crate::game::{Action, IslandGame};

/// 样例训练员：按配置顺序轮转训练
pub struct IslandTrainer {
    /// 剧本配置（训练优先顺序）
    config: IslandConfig,
}

impl IslandTrainer {
    /// 用剧本配置构造训练员
    pub fn new(config: IslandConfig) -> Self {
        Self { config }
    }

    /// 取当前回合偏好的训练下标（0-4）
    fn preferred_training(&self, turn: i32) -> Result<usize> {
        let order = &self.config.sample_order;
        let turn = usize::try_from(turn).map_err(|_| anyhow!("回合不能为负数"))?;
        let index = turn.checked_rem(order.len()).ok_or_else(|| anyhow!("训练顺序为空"))?;
        Ok(order[index])
    }
}

impl Trainer<IslandGame> for IslandTrainer {
    fn select_action(&self, game: &IslandGame, actions: &[Action], _rng: &mut StdRng) -> Result<usize> {
        if actions.is_empty() {
            return Err(anyhow!("没有合法候选"));
        }
        if actions.len() == 1 || matches!(actions.first(), Some(Action::Plan(_))) {
            return Ok(0);
        }
        let train = self.preferred_training(game.turn())?;
        let preferred = actions
            .iter()
            .position(|action| matches!(action, Action::Train(idx) if usize::from(*idx) == train));
        Ok(preferred.unwrap_or(0))
    }

    fn select_choice(&self, _game: &IslandGame, _choices: &[Vec<EventChoice>], _rng: &mut StdRng) -> Result<usize> {
        // 模板留白：真实剧本在这里按事件内容选择（可用 `select_event_choice` 拿完整事件）
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferred_training_wraps() -> Result<()> {
        let trainer = IslandTrainer::new(IslandConfig::parse("sample_order = [0, 2, 4]", None)?);
        assert_eq!(trainer.preferred_training(0)?, 0);
        assert_eq!(trainer.preferred_training(1)?, 2);
        assert_eq!(trainer.preferred_training(2)?, 4);
        assert_eq!(trainer.preferred_training(3)?, 0);
        assert!(trainer.preferred_training(-1).is_err());
        Ok(())
    }
}

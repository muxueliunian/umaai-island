//! 角色状态的还原、事件增减与训练失败率修正。

use anyhow::{Result, bail, ensure};
use umaai_core::gamedata::EventChoice;
use umaai_core::{Ill, UmaFlags};
use umasim::game::UmaFlagsExt;

use super::IslandGame;

// 底座的组 6 标记随疾病和事件更新。这里只补充上手等级和独立的组 10。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::game) struct TrainerEffects {
    expert: bool,
    creek_bias: i8,
}

impl IslandGame {
    pub(in crate::game) fn restore_conditions(&mut self, ids: &[u32], warnings: &mut Vec<String>) -> Result<()> {
        let mut flags = UmaFlags::default();
        let mut trainer = TrainerEffects::default();
        for &id in ids {
            match id {
                0 => bail!("角色状态 ID 不能为零"),
                1 => flags.ill.insert(Ill::NIGHT),
                2 => flags.ill.insert(Ill::LAZY),
                3 => flags.ill.insert(Ill::SKIN),
                4 => flags.ill.insert(Ill::FAT),
                5 => flags.ill.insert(Ill::HEADACHE),
                6 | 10 | 11 => {
                    ensure!(!flags.good_trainer && !flags.bad_trainer, "组 6 的练习状态冲突");
                    if id == 6 {
                        flags.bad_trainer = true;
                        flags.ill.insert(Ill::BAD_TRAINER);
                    } else {
                        flags.good_trainer = true;
                        trainer.expert = id == 11;
                    }
                }
                7 => flags.qiezhe = true,
                8 => flags.aijiao = true,
                12 | 13 => {
                    ensure!(trainer.creek_bias == 0, "组 10 的超级小溪状态冲突");
                    trainer.creek_bias = if id == 12 { 2 } else { -2 };
                }
                25 => flags.positive_thinking_count += 1,
                26 => flags.lucky_count += 1,
                32 => flags.refresh_mind += 1,
                _ => warnings.push(format!("保留角色状态 {id}，推演未单独模拟该效果")),
            }
        }
        self.base.uma.flags = flags;
        self.trainer_effects = trainer;
        Ok(())
    }

    /// 估值与结算按相同顺序处理幸运保护、获得和解除状态。
    pub(crate) fn event_flags(&self, row: &EventChoice) -> UmaFlags {
        let mut after = self.base.uma.flags.clone();
        if let Some(mut add) = row.add_flags.clone() {
            if after.lucky_count > 0 && (add.bad_trainer || !add.ill.is_empty()) {
                after.lucky_count -= 1;
                add.bad_trainer = false;
                add.ill = Ill::NONE;
            }
            after.add(&add);
        }
        if let Some(remove) = &row.remove_flags {
            after.remove(remove);
        }
        after
    }

    pub(super) fn set_event_flags(&mut self, flags: UmaFlags) {
        // 失去练习上手◎后，新获得的普通上手不能继承旧等级。
        self.trainer_effects.expert &= flags.good_trainer;
        self.base.uma.flags = flags;
    }

    pub(in crate::game) fn trainer_bias(&self) -> i8 {
        let flags = &self.base.uma.flags;
        let practice = if flags.bad_trainer {
            2
        } else if flags.good_trainer && self.trainer_effects.expert {
            -5
        } else if flags.good_trainer {
            -2
        } else {
            0
        };
        practice + self.trainer_effects.creek_bias
    }
}

//! 实局还原、训练和事件共用的角色状态与失败率修正。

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

impl TrainerEffects {
    // 快照和事件共用底座可表达的状态及其互斥规则。返回 false 表示编号不在这个集合内。
    fn add_flag(flags: &mut UmaFlags, id: u32) -> Result<bool> {
        if matches!(id, 6 | 10) {
            ensure!(!flags.good_trainer && !flags.bad_trainer, "组 6 的练习状态冲突");
        }
        match id {
            1 => flags.ill.insert(Ill::NIGHT),
            2 => flags.ill.insert(Ill::LAZY),
            3 => flags.ill.insert(Ill::SKIN),
            4 => flags.ill.insert(Ill::FAT),
            5 => flags.ill.insert(Ill::HEADACHE),
            6 => {
                flags.bad_trainer = true;
                flags.ill.insert(Ill::BAD_TRAINER);
            }
            7 => flags.qiezhe = true,
            8 => flags.aijiao = true,
            10 => flags.good_trainer = true,
            25 => flags.positive_thinking_count += 1,
            26 => flags.lucky_count += 1,
            32 => flags.refresh_mind += 1,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// 将可以直接结算的状态写入事件结果，拒绝无法由事件旗标表达的状态。
    pub(in crate::game) fn add_event_condition(row: &mut EventChoice, id: u32) -> Result<()> {
        let flags = row.add_flags.get_or_insert_default();
        ensure!(Self::add_flag(flags, id)?, "未知事件状态 {id}");
        Ok(())
    }

    fn restore(ids: &[u32], warnings: &mut Vec<String>) -> Result<(UmaFlags, Self)> {
        let mut flags = UmaFlags::default();
        let mut trainer = Self::default();
        for &id in ids {
            let flag = match id {
                0 => bail!("角色状态 ID 不能为零"),
                11 => {
                    trainer.expert = true;
                    10
                }
                12 | 13 => {
                    ensure!(trainer.creek_bias == 0, "组 10 的超级小溪状态冲突");
                    trainer.creek_bias = if id == 12 { 2 } else { -2 };
                    continue;
                }
                _ => id,
            };
            if !Self::add_flag(&mut flags, flag)? {
                warnings.push(format!("保留角色状态 {id}，推演未单独模拟该效果"));
            }
        }
        Ok((flags, trainer))
    }

    // 失去练习上手◎后，新获得的普通上手不能继承旧等级。
    fn commit(&mut self, current: &mut UmaFlags, next: UmaFlags) {
        self.expert &= next.good_trainer;
        *current = next;
    }

    fn bias(&self, flags: &UmaFlags) -> i8 {
        let practice = if flags.bad_trainer {
            2
        } else if flags.good_trainer && self.expert {
            -5
        } else if flags.good_trainer {
            -2
        } else {
            0
        };
        practice + self.creek_bias
    }
}

// 训练失败和事件获得疾病都先消耗幸运保护，成功获得状态后再处理组 6 互斥。
fn apply_gain(flags: &mut UmaFlags, mut gain: UmaFlags) {
    if flags.lucky_count > 0 && (gain.bad_trainer || !gain.ill.is_empty()) {
        flags.lucky_count -= 1;
        gain.bad_trainer = false;
        gain.ill = Ill::NONE;
    }
    flags.add(&gain);
    if gain.good_trainer {
        flags.remove(&UmaFlags {
            bad_trainer: true,
            ..Default::default()
        });
    } else if gain.bad_trainer || gain.ill.contains(Ill::BAD_TRAINER) {
        flags.good_trainer = false;
    }
}

impl IslandGame {
    pub(in crate::game) fn restore_conditions(&mut self, ids: &[u32], warnings: &mut Vec<String>) -> Result<()> {
        (self.base.uma.flags, self.trainer_effects) = TrainerEffects::restore(ids, warnings)?;
        Ok(())
    }

    /// 训练失败命中练习下手后的状态，包含幸运保护和组 6 互斥。
    pub(crate) fn bad_trainer_flags(&self) -> UmaFlags {
        let mut after = self.base.uma.flags.clone();
        let injury = UmaFlags {
            bad_trainer: true,
            ..Default::default()
        };
        apply_gain(&mut after, injury);
        after
    }

    /// 估值与结算按相同顺序处理幸运保护、获得和解除状态。
    pub(crate) fn event_flags(&self, row: &EventChoice) -> UmaFlags {
        let mut after = self.base.uma.flags.clone();
        if let Some(add) = &row.add_flags {
            apply_gain(&mut after, add.clone());
        }
        if let Some(remove) = &row.remove_flags {
            after.remove(remove);
        }
        after
    }

    pub(in crate::game) fn set_event_flags(&mut self, flags: UmaFlags) {
        self.trainer_effects.commit(&mut self.base.uma.flags, flags);
    }

    pub(in crate::game) fn trainer_bias(&self) -> i8 {
        self.trainer_effects.bias(&self.base.uma.flags)
    }
}

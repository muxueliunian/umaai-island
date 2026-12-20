//! 用户可选择的事件分支及可见的已学技能输入，独立于本局推进状态。

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// 塔克解锁、第三段外出与每段外出后追加事件的选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct TuckerChoices {
    /// 解锁时选择回复体力和技能 Pt。默认选择三项属性和直線回復。
    pub recover_on_unlock: bool,
    /// 第三段外出选择回复体力。默认选择五维和技能 Pt。
    pub recover_on_third: bool,
    /// 各段自动外出是否允许领取发展 Pt。允许时会避开可留到用券后再触发的补券，技能 Pt 照常领取。
    pub gain_development: [bool; 5],
}

impl Default for TuckerChoices {
    fn default() -> Self {
        Self {
            recover_on_unlock: false,
            recover_on_third: false,
            gain_development: [true; 5],
        }
    }
}

/// 行动前已经学会的各类技能数量。未提供的类别按零个处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LearnedSkills {
    pub(crate) speed: u16,
    pub(crate) acceleration: u16,
    pub(crate) recovery: u16,
}

impl LearnedSkills {
    /// 依次记录已学的速度、加速和体力回复技能数。上限由各卡固有单独决定。
    #[must_use]
    pub const fn new(speed: u16, acceleration: u16, recovery: u16) -> Self {
        Self { speed, acceleration, recovery }
    }

    pub(crate) fn count(self, category: i32) -> Result<i32> {
        let count = match category {
            1 => self.speed,
            2 => self.acceleration,
            3 => self.recovery,
            _ => bail!("未知的已学技能类别 {category}"),
        };
        Ok(i32::from(count))
    }
}

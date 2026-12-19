//! 实测面板只参与此处对照，不能写入局面或训练估值。

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use umasim::game::Game;

use super::{OnlineRoot, RestoreError};
use crate::{Action, TrainingPreview};

/// 一个可执行训练指令的实测成功预览。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedPanel {
    /// 主页指令编号。
    pub command_id: u16,
    /// 两层五维显示增量之和。
    pub five_status: [i32; 5],
    /// 两层技能 Pt 增量之和。
    pub skill_pt: i32,
    /// 未截断的有符号体力变化。
    pub vital: i32,
    /// 失败百分比。
    pub failure_rate: u8,
    /// 发展 Pt 增量。
    pub development: u16,
}

/// 同一指令同一字段的差异。expected 为服务端观测，actual 为本地计算。
#[derive(Debug, Clone, Serialize)]
pub struct PanelMismatch {
    /// 主页指令编号。
    pub command_id: u16,
    /// 字段路径，五维数组使用零基下标。
    pub field: String,
    /// 服务端显示值。
    pub expected: i32,
    /// 本地还原值。
    pub actual: i32,
    /// training_preview 或 panel_preview。
    pub source: &'static str,
}

impl ObservedPanel {
    fn values(&self) -> [i32; 9] {
        let [a, b, c, d, e] = self.five_status;
        [
            a,
            b,
            c,
            d,
            e,
            self.skill_pt,
            self.vital,
            self.failure_rate.into(),
            self.development.into(),
        ]
    }
}

fn values(preview: &TrainingPreview) -> [i32; 9] {
    let mut values = [0; 9];
    for (i, dst) in values[..6].iter_mut().enumerate() {
        *dst = preview.lower[i] + preview.upper[i];
    }
    values[6] = preview.vitality;
    values[7] = preview.failure_rate.into();
    values[8] = preview.development.into();
    values
}

impl OnlineRoot {
    fn train_commands(&self) -> Result<BTreeMap<u16, Action>> {
        let day = self.game.day()?;
        let mut enabled = BTreeMap::new();
        for action in self.game.list_actions()? {
            if matches!(action, Action::Train(_) | Action::IslandTrain) {
                let id = action.command_id(day)?.context("训练指令没有编号")?;
                enabled.insert(id, action);
            }
        }
        Ok(enabled)
    }

    /// 按实际准入集合双检。面板缺失、重复、额外指令均拒绝；有差异时返回全部差异。
    pub fn verify_panels(&self, observed: &[ObservedPanel]) -> Result<Vec<PanelMismatch>, RestoreError> {
        let input = self.panel.as_ref().context("规划没有训练面板")?;
        let mut commands = self.train_commands()?;
        let mut differences = Vec::new();
        for panel in observed {
            let id = panel.command_id;
            let action = commands
                .remove(&id)
                .with_context(|| format!("面板指令 {id} 重复或不可用"))?;
            let primary = values(&self.game.training_preview(&action)?);
            let audit = values(&self.game.panel_preview(input, id)?);
            for (i, expected) in panel.values().into_iter().enumerate() {
                let (actual, source) = if primary[i] != expected {
                    (primary[i], "training_preview")
                } else if audit[i] != expected {
                    (audit[i], "panel_preview")
                } else {
                    continue;
                };
                differences.push(PanelMismatch {
                    command_id: id,
                    field: match i {
                        5 => "skill_pt".into(),
                        6 => "vital".into(),
                        7 => "failure_rate".into(),
                        8 => "development".into(),
                        _ => format!("five_status[{i}]"),
                    },
                    expected,
                    actual,
                    source,
                });
            }
        }
        if !commands.is_empty() {
            return Err(RestoreError::Incomplete("observed_panels 缺少启用训练指令"));
        }
        Ok(differences)
    }
}

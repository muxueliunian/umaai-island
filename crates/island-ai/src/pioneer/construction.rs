//! 还原评价后的当前期次、锁定计划和可供下一次规划选择的直接升级。

use anyhow::{Context, Result, ensure};
use island_core::IslandData;
use island_core::game::restore::{CheckPoint, ConstructionInput, LegalUpgrade, PlanEntry, PlanningInput};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Progress {
    pioneer_info: Info,
    facility_info_array: [Facility; 6],
    planning_info_array: Vec<PlanEntry>,
    check_point_info_array: Vec<Review>,
}

#[derive(Deserialize)]
struct Info {
    pioneer_pt: u32,
    planning_cost: u32,
    gain_shima_training_pt_array: [u32; 2],
}

#[derive(Deserialize)]
struct Facility {
    facility_id: u16,
    state_id: u16,
}

#[derive(Deserialize)]
struct Review {
    check_point_type: u8,
    result_state: u8,
}

impl Progress {
    pub(super) fn snapshot(mut self, tickets: Option<u8>) -> Result<ConstructionInput> {
        self.facility_info_array.sort_by_key(|row| row.facility_id);
        let mut facilities = [0; 6];
        for (slot, facility) in self.facility_info_array.iter().enumerate() {
            ensure!(usize::from(facility.facility_id) == 101 + slot, "设施槽位缺失或重复");
            facilities[slot] = facility.state_id;
        }
        self.planning_info_array.sort_by_key(|item| item.priority);
        let check_points: Vec<_> = self
            .check_point_info_array
            .into_iter()
            .map(|row| CheckPoint {
                period: row.check_point_type,
                result_state: row.result_state,
            })
            .collect();
        ensure!(check_points.len() <= 5, "评价期数越界");
        let period = (check_points.len() < 5).then_some(check_points.len() as u8 + 1);
        Ok(ConstructionInput {
            period,
            facilities,
            pioneer_pt: self.pioneer_info.pioneer_pt,
            planning_cost: self.pioneer_info.planning_cost,
            tickets,
            active_plan: self.planning_info_array,
            check_points,
            gain_shima_training_pt_array: self.pioneer_info.gain_shima_training_pt_array.into(),
            settled: None,
        })
    }
}

// 主页未下发规划升级图。仅从当前已建设施和岛仓静态表获取直接升级，不读稍后玩家提交的目标。
pub(super) fn options(progress: &ConstructionInput, data: &IslandData) -> Result<PlanningInput> {
    let mut legal_upgrades = Vec::new();
    let options = data.upgrade_options(&progress.facilities)?;
    for (&from, edges) in progress.facilities.iter().zip(options) {
        for edge in edges {
            legal_upgrades.push(LegalUpgrade {
                facility_id: from / 100,
                current_state_id: from,
                target_state_id: edge.target(),
                cost: edge.cost().into(),
            });
        }
    }
    Ok(PlanningInput {
        period: progress.period.context("评价结束后不能规划")?,
        planning_cost: progress.planning_cost,
        legal_upgrades,
    })
}

//! 六种设施按完整状态编号查找直接升级，费用以发展 Pt 计。

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use super::check_ids;

/// 经校验的设施升级图，包含未建设状态和满级状态。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Tables")]
pub struct Facilities {
    by_state: BTreeMap<u16, Vec<Upgrade>>,
}

/// 从当前设施状态可直接完成的一次升级。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Upgrade {
    target: u16,
    cost: u16,
}

impl Upgrade {
    /// 建成后的完整状态编号，包含本能或熟练路线。
    pub fn target(&self) -> u16 {
        self.target
    }

    /// 此次升级所需的发展 Pt。
    pub fn cost(&self) -> u16 {
        self.cost
    }
}

impl Facilities {
    /// 按速、耐、力、根、智、海之家排列的未建设状态。
    pub const INITIAL: [u16; 6] = [10100, 10200, 10300, 10400, 10500, 10600];

    /// 返回已知状态所在的设施下标，顺序与 [Self::INITIAL] 一致。
    pub fn slot(&self, state: u16) -> Result<usize> {
        self.upgrades(state)?;
        Ok(usize::from(state / 100 - 101))
    }

    /// 按目标编号升序返回可直接升级的选项。满级返回空切片，未知状态报错。
    pub fn upgrades(&self, from: u16) -> Result<&[Upgrade]> {
        self.by_state
            .get(&from)
            .map(Vec::as_slice)
            .with_context(|| format!("未知设施状态 {from}"))
    }

    /// 返回一步升级所需的发展 Pt。跨设施、跳级或变更已选路线均报错。
    pub fn cost(&self, from: u16, to: u16) -> Result<u16> {
        self.upgrades(from)?
            .iter()
            .find(|edge| edge.target == to)
            .map(Upgrade::cost)
            .with_context(|| format!("设施不能从 {from} 直接升级到 {to}"))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tables {
    facility_kind: [KindRow; 6],
    facility_state: Vec<StateRow>,
    facility_lv_up: Vec<UpgradeRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KindRow {
    facility_id: u16,
    command_id: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateRow {
    id: u16,
    facility_id: u16,
    facility_lv: u16,
    icon_id: u16,
    state_id: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpgradeRow {
    id: u16,
    facility_id: u16,
    current_state_id: u16,
    target_state_id: u16,
    cost: u16,
}

impl StateRow {
    fn validate(&self) -> Result<()> {
        let state = self.state_id;
        let kind = self.facility_id;
        let route = state % 10;
        ensure!(
            state / 100 == kind && state / 10 % 10 == self.facility_lv,
            "facility_state 状态 {state} 的设施或等级不符"
        );
        let icon = match (kind, self.facility_lv, route) {
            (101..=106, 0, 0) => 0,
            (106, 1..=3, 0) => kind * 10 + self.facility_lv,
            (101..=105, 1 | 2, 0) => kind * 10 + 1,
            (101..=105, 3 | 4, 1 | 2) => kind * 10 + 1 + route,
            (101..=105, 5, 1 | 2) => kind * 10 + 3 + route,
            _ => bail!("facility_state 非法设施状态 {state}"),
        };
        ensure!(self.icon_id == icon, "facility_state 状态 {state} 的图标不符");
        Ok(())
    }
}

impl UpgradeRow {
    fn validate(&self) -> Result<()> {
        let from = self.current_state_id;
        let to = self.target_state_id;
        let level = to / 10 % 10;
        ensure!(
            from / 100 == self.facility_id
                && to / 100 == self.facility_id
                && from / 10 % 10 + 1 == level
                && (from.is_multiple_of(10) || from % 10 == to % 10),
            "facility_lv_up 非法升级 {from} → {to}"
        );
        // 海之家从二级起多一格。训练设施的本能路线和满级各多一格。
        let cells = if self.facility_id == 106 {
            2 + u16::from(level >= 2)
        } else {
            1 + u16::from(to % 10 == 1) + u16::from(level == 5)
        };
        ensure!(
            self.cost == cells * 100,
            "facility_lv_up 升级 {from} → {to} 的费用 {} 不符",
            self.cost
        );
        Ok(())
    }
}

impl TryFrom<Tables> for Facilities {
    type Error = anyhow::Error;

    fn try_from(mut tables: Tables) -> Result<Self> {
        tables.facility_kind.sort_unstable_by_key(|row| row.facility_id);
        for (row, kind) in tables.facility_kind.iter().zip(101..=106) {
            let command = if kind == 106 { 0 } else { 3500 + kind };
            ensure!(
                row.facility_id == kind && row.command_id == command,
                "facility_kind 设施 {kind} 缺失或对应指令错误"
            );
        }

        check_ids("facility_state", tables.facility_state.iter().map(|row| row.id), 49)?;
        let mut by_state = BTreeMap::new();
        for row in tables.facility_state {
            row.validate()?;
            ensure!(
                by_state.insert(row.state_id, Vec::<Upgrade>::new()).is_none(),
                "facility_state 重复状态 {}",
                row.state_id
            );
        }

        // 49 个合法状态中只有 6 个初态。其余每个目标都只有唯一的合法前置状态。
        check_ids("facility_lv_up", tables.facility_lv_up.iter().map(|row| row.id), 43)?;
        tables.facility_lv_up.sort_unstable_by_key(|row| row.target_state_id);
        for row in tables.facility_lv_up {
            row.validate()?;
            let from = row.current_state_id;
            let target = row.target_state_id;
            ensure!(by_state.contains_key(&target), "facility_lv_up 未知目标状态 {target}");
            let edges = by_state
                .get_mut(&from)
                .with_context(|| format!("facility_lv_up 未知起始状态 {from}"))?;
            ensure!(
                edges.last().is_none_or(|edge| edge.target != target),
                "facility_lv_up 重复升级 {from} → {target}"
            );
            edges.push(Upgrade { target, cost: row.cost });
        }
        Ok(Self { by_state })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IslandData, testing};

    #[test]
    fn routes_and_costs_follow_current_state() -> Result<()> {
        let data = IslandData::load(testing::data_dir())?;
        let graph = data.facilities();
        for (slot, state) in Facilities::INITIAL.into_iter().enumerate() {
            assert_eq!(graph.slot(state)?, slot);
        }
        let branches = graph.upgrades(10120)?;
        assert_eq!(branches.iter().map(Upgrade::target).collect::<Vec<_>>(), [10131, 10132]);
        assert_eq!(graph.cost(10142, 10152)?, 200);
        assert_eq!(graph.cost(10141, 10151)?, 300);
        assert_eq!(graph.cost(10610, 10620)?, 300);
        assert!(graph.upgrades(10630)?.is_empty());
        for (from, to) in [(10100, 10210), (10110, 10131), (10131, 10142), (10630, 10640)] {
            assert!(graph.cost(from, to).is_err());
        }
        assert!(graph.slot(10130).is_err());
        Ok(())
    }

    #[test]
    fn reject_inconsistent_rows() -> Result<()> {
        let rows = crate::data::assets()?["facilities"].take();
        for (table, id, field, value) in [
            ("facility_kind", 101, "command_id", 3602),
            ("facility_state", 4, "state_id", 10130),
            ("facility_state", 1, "id", 2),
            ("facility_lv_up", 1, "target_state_id", 10210),
            ("facility_lv_up", 4, "current_state_id", 10132),
            ("facility_lv_up", 5, "cost", 200),
        ] {
            let mut bad = rows.clone();
            let key = if table == "facility_kind" { "facility_id" } else { "id" };
            let row = bad[table]
                .as_array_mut()
                .expect("设施表")
                .iter_mut()
                .find(|row| row[key] == id)
                .expect("待修改的行");
            row[field] = value.into();
            assert!(
                serde_json::from_value::<Facilities>(bad).is_err(),
                "{table} {id} {field}"
            );
        }
        let mut duplicate = rows.clone();
        let edges = duplicate["facility_lv_up"].as_array_mut().expect("升级表");
        let second_id = edges[1]["id"].take();
        edges[1] = edges[0].clone();
        edges[1]["id"] = second_id;
        assert!(serde_json::from_value::<Facilities>(duplicate).is_err());
        let mut missing = rows;
        missing["facility_lv_up"].as_array_mut().expect("升级表").pop();
        assert!(serde_json::from_value::<Facilities>(missing).is_err());
        Ok(())
    }
}

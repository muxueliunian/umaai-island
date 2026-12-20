//! 主页准入、六格站位和用于双检的两层实测面板。

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use island_core::game::restore::{ConstructionInput, HomeInput, ObservedPanel, PlanningInput, Positions};
use island_core::{Action, IslandData, PanelSeat};
use serde::Deserialize;

use super::Turn;
use super::construction::{Progress, options};

#[derive(Deserialize)]
pub(super) struct Home {
    special_home_id: Option<u32>,
    disable_command_id_array: Vec<u16>,
    disable_command_info_array: Vec<Disabled>,
    command_info_array: Vec<Command>,
}

#[derive(Deserialize)]
struct Disabled {
    command_id: u16,
}

#[derive(Deserialize)]
struct Command {
    command_id: u16,
    command_type: u8,
    is_enable: u8,
    failure_rate: u8,
    level: Option<u8>,
    training_partner_array: Vec<u32>,
    tips_event_partner_array: Vec<u32>,
    params_inc_dec_info_array: Vec<Param>,
}

#[derive(Deserialize)]
struct Extra {
    command_id: u16,
    params_inc_dec_info_array: Vec<Param>,
}

#[derive(Deserialize)]
struct Param {
    target_type: u16,
    value: i32,
}

#[derive(Deserialize)]
struct Development {
    command_id: u16,
    gain_num: u16,
}

#[derive(Deserialize)]
struct Partner {
    target_id: u32,
    chara_id: u32,
    is_pioneer_team: u8,
}

#[derive(Deserialize)]
struct Group {
    facility_id: u16,
    training_partner_id_array: Vec<u32>,
}

#[derive(Deserialize)]
struct IslandTraining {
    remain_num: u8,
    shima_training_partner_info_array: Vec<Group>,
}

#[derive(Deserialize)]
pub(super) struct Island {
    #[serde(flatten)]
    progress: Progress,
    command_info_array: Vec<Extra>,
    evaluation_info_array: Vec<Partner>,
    shima_training_info: Option<IslandTraining>,
    pioneer_point_gain_info_array: Vec<Development>,
}

pub(super) struct Board {
    pub(super) seats: [PanelSeat; 6],
    pub(super) hints: [bool; 6],
    pub(super) staff: Positions,
    pub(super) pj_total: u8,
    pub(super) observed: Vec<ObservedPanel>,
}

impl Home {
    pub(super) fn apply(&self, input: &mut HomeInput) -> Result<()> {
        input.special_home_id = self.special_home_id;
        input.disabled_commands.clone_from(&self.disable_command_id_array);
        input
            .disabled_commands
            .extend(self.disable_command_info_array.iter().map(|c| c.command_id));
        for cmd in &self.command_info_array {
            match cmd.is_enable {
                1 => input.enabled_commands.push(cmd.command_id),
                0 => input.disabled_commands.push(cmd.command_id),
                _ => bail!("主页启用标志无效"),
            }
        }
        Ok(())
    }

    fn command(&self, id: u16) -> Result<&Command> {
        let mut found = self
            .command_info_array
            .iter()
            .filter(|c| c.command_type == 1 && c.command_id == id);
        let command = found.next().with_context(|| format!("缺少训练指令 {id}"))?;
        ensure!(found.next().is_none(), "训练指令 {id} 重复");
        Ok(command)
    }
}

impl Board {
    fn add_partners(&mut self, island: &Island, slot: u8, people: &[u32]) -> Result<()> {
        let seat = self.seats.get_mut(usize::from(slot)).context("站位越界")?;
        for &id in people {
            match id {
                1..=6 => seat.cards.push(usize::try_from(id - 1)?),
                102 => self.staff.yayoi = Some(slot),
                103 => self.staff.reporter = Some(slot),
                _ => {
                    let partner = island
                        .evaluation_info_array
                        .iter()
                        .find(|p| p.target_id == id)
                        .with_context(|| format!("未登记的训练伙伴 {id}"))?;
                    if id == 113 && partner.chara_id == 9049 && partner.is_pioneer_team == 0 {
                        continue;
                    }
                    ensure!(partner.is_pioneer_team == 1, "未知的编组外成员 {id}");
                    seat.pj = seat.pj.checked_add(1).context("PJ 人数越界")?;
                }
            }
        }
        Ok(())
    }

    fn observe(&mut self, cmd: &Command, island: &Island, day: u8, verify: bool) -> Result<()> {
        for &id in &cmd.tips_event_partner_array {
            if (1..=6).contains(&id) {
                self.hints[(id - 1) as usize] = true;
            }
        }
        if verify {
            self.observed.push(island.panel(cmd, day)?);
        }
        Ok(())
    }
}

impl Island {
    pub(super) fn construction(
        self,
        turn: &Turn,
        tickets: Option<u8>,
        data: &IslandData,
    ) -> Result<(ConstructionInput, Option<PlanningInput>)> {
        if !turn.camp {
            let current = self.shima_training_info.as_ref().context("缺少岛训练库存")?;
            ensure!(Some(current.remain_num) == tickets, "岛训券库存与历史冲突");
        }
        let construction = self.progress.snapshot(tickets)?;
        let planning = turn.plan().then(|| options(&construction, data)).transpose()?;
        Ok((construction, planning))
    }

    pub(super) fn board(&self, home: &Home, constraints: &HomeInput, turn: &Turn) -> Result<Board> {
        let mut board = Board {
            seats: std::array::from_fn(|_| PanelSeat { cards: Vec::new(), pj: 0 }),
            hints: [false; 6],
            staff: Positions { yayoi: None, reporter: None },
            pj_total: self
                .evaluation_info_array
                .iter()
                .filter(|p| p.target_id > 6 && p.is_pioneer_team == 1)
                .count()
                .try_into()?,
            observed: Vec::new(),
        };
        // 后四期规划尚未落位。目标赛日可能误亮 3101，强制赛没有可选训练。
        if turn.after_action() || constraints.goal_due.is_some_and(|g| g.condition_type == 1) {
            return Ok(board);
        }
        let enabled = |id| constraints.enabled_commands.contains(&id) && !constraints.disabled_commands.contains(&id);
        for (slot, level) in turn.levels().into_iter().enumerate() {
            let id = Action::Train(slot as u8)
                .command_id(turn.day)?
                .context("缺少五训编号")?;
            let cmd = home.command(id)?;
            ensure!(cmd.level.is_none_or(|lv| lv.max(1) == level), "指令 {id} 训练等级冲突");
            board.add_partners(self, slot as u8, &cmd.training_partner_array)?;
            if enabled(id) {
                board.observe(cmd, self, turn.day, turn.verify())?;
            }
        }
        if let Some(indoor) = self.shima_training_info.as_ref().and_then(|training| {
            training
                .shima_training_partner_info_array
                .iter()
                .find(|g| g.facility_id == 106)
        }) {
            board.add_partners(self, 5, &indoor.training_partner_id_array)?;
        }
        if enabled(3101) && !matches!(constraints.special_home_id, Some(1 | 2 | 7 | 8)) {
            board.observe(home.command(3101)?, self, turn.day, turn.verify())?;
        }
        Ok(board)
    }

    fn panel(&self, cmd: &Command, day: u8) -> Result<ObservedPanel> {
        let id = cmd.command_id;
        let extra = self
            .command_info_array
            .iter()
            .find(|x| x.command_id == id)
            .with_context(|| format!("指令 {id} 缺少剧本层"))?;
        let lower = gains(&cmd.params_inc_dec_info_array)?;
        let upper = gains(&extra.params_inc_dec_info_array)?;
        ensure!(
            lower.contains_key(&10) && lower.contains_key(&30),
            "指令 {id} 缺体力或技能 Pt"
        );
        let sum = |kind| -> Result<i32> {
            let base = lower.get(&kind).copied().unwrap_or_default();
            base.checked_add(upper.get(&kind).copied().unwrap_or_default())
                .context("面板增量溢出")
        };
        let development = match self.pioneer_point_gain_info_array.iter().find(|x| x.command_id == id) {
            Some(row) => row.gain_num,
            None if !(3..=60).contains(&day) => 0,
            None => bail!("指令 {id} 缺发展 Pt"),
        };
        Ok(ObservedPanel {
            command_id: id,
            five_status: [sum(1)?, sum(2)?, sum(3)?, sum(4)?, sum(5)?],
            skill_pt: sum(30)?,
            vital: sum(10)?,
            failure_rate: cmd.failure_rate,
            development,
        })
    }
}

fn gains(rows: &[Param]) -> Result<BTreeMap<u16, i32>> {
    let mut result = BTreeMap::new();
    for p in rows {
        ensure!(result.insert(p.target_type, p.value).is_none(), "训练面板字段重复");
    }
    Ok(result)
}

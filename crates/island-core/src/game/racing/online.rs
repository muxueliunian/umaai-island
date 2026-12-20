//! 在线目标和报名清单仅约束当天。已结算的赛果只登记，不重放奖励。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use umasim::game::base::BaseGame;

use super::{Aptitudes, Branch, RaceGoal, RaceProgram, RaceRecord, Races, Schedule, Target, calendar, goals};
use crate::game::{Action, IslandGame, Stage};

/// 台服当日路线目标。条件为比赛时，节目号必须是实际可报名的单场编号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoalInput {
    /// 台服路线目标行编号。
    pub route_race_id: u32,
    /// 目标到期的游戏回合，从 1 开始。
    pub turn: u8,
    /// 台服目标赛事类型。
    pub race_type: u8,
    /// 达成条件类型，1 为比赛。
    pub condition_type: u32,
    /// 条件引用的目标编号，可能是比赛组号。
    pub condition_id: u32,
    /// 条件第一参数，比赛目标为最差达标名次，零表示参加即可。
    pub condition_value_1: u32,
    /// 本局生效的比赛节目，非比赛条件留空。
    #[serde(default)]
    pub program_id: Option<u32>,
}

/// 一场已结算的比赛。续关只保留最终结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RaceInput {
    /// 报名的游戏回合，从 1 开始。
    pub turn: u8,
    /// 台服比赛节目编号。
    pub program_id: u32,
    /// 实际名次，从 1 开始。
    pub result_rank: u8,
    /// 赛后新增粉丝，缺失时不推算。当前累计粉丝以实测状态为准。
    pub fans_gained: Option<i32>,
}

/// 主页的行动限制、目标与已结算赛果。非首期规划只需路线与历史。
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HomeInput {
    /// 当日启用的主页指令编号。
    pub enabled_commands: Vec<u16>,
    /// 当日显式禁用指令的并集，优先于启用清单。
    pub disabled_commands: Vec<u16>,
    /// 特殊主页编号，1、2、7、8 禁止岛训练。
    pub special_home_id: Option<u32>,
    /// 台服路线编号，缺失时按衣装定位并告警。
    pub route_id: Option<u32>,
    /// 当日实际目标。已跳过的条件目标留空。
    pub goal_due: Option<GoalInput>,
    /// 服务器当日赛事清单，包含目标赛与非自选赛。
    pub available_races: Vec<u32>,
    /// 已结算赛果，按游戏回合严格递增，期末规划可含当天。
    pub race_history: Vec<RaceInput>,
}

#[derive(Deserialize)]
struct Route {
    id: u32,
    goals: Vec<GoalInput>,
}

static ROUTES: LazyLock<serde_json::Result<BTreeMap<u32, Route>>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../../data/tw_routes.json")));

impl Route {
    fn for_uma(uma: u32) -> Result<Option<&'static Self>> {
        let chara = goals::taiwan_chara(uma)?;
        let routes = ROUTES.as_ref().map_err(|err| anyhow!("解析台服路线表失败：{err}"))?;
        Ok(routes.get(&chara))
    }

    // 只读取服务端实际保留的路线分支，不能按日期猜测同日的多个目标。
    fn active_goal(&self, day: u8, rows: &[u32]) -> Result<Option<GoalInput>> {
        let mut active = self
            .goals
            .iter()
            .filter(|goal| goal.turn == day && rows.contains(&goal.route_race_id))
            .copied();
        let goal = active.next();
        ensure!(active.next().is_none(), "T{day} 多个目标行同时生效");
        Ok(goal)
    }

    fn validate(&self, uma: u32, input: &HomeInput, warnings: &mut Vec<String>) -> Result<()> {
        if let Some(id) = input.route_id {
            ensure!(id == self.id, "衣装 {uma} 的 route_id 应为 {}，收到 {id}", self.id);
        } else {
            warnings.push(format!("缺少 route_id，按衣装 {uma} 采用台服路线 {}", self.id));
        }
        if let Some(goal) = input.goal_due {
            let row = GoalInput { program_id: None, ..goal };
            ensure!(
                self.goals.contains(&row),
                "T{} goal_due 与台服路线目标行不符",
                goal.turn
            );
        }
        Ok(())
    }
}

impl HomeInput {
    /// 按台服生效的路线行和当日报名清单登记目标。URA 比赛组须对应唯一可报节目。
    /// 仅用于行动前主页，建设规划不登记当日比赛。
    pub fn set_entries(&mut self, uma: u32, day: u8, rows: &[u32], offered: Vec<u32>) -> Result<()> {
        let route = Route::for_uma(uma)?.context("台服缺少角色路线")?;
        ensure!(self.route_id == Some(route.id), "衣装 {uma} 与台服路线不符");
        let mut due = route.active_goal(day, rows)?;
        if let Some(goal) = &mut due
            && goal.condition_type == 1
        {
            let id = match goal.condition_id {
                10001..=10003 => {
                    let [id] = offered.as_slice() else {
                        anyhow::bail!("T{day} URA 报名节目不唯一");
                    };
                    *id
                }
                id => id,
            };
            ensure!(offered.contains(&id), "T{day} 目标节目 {id} 未出现在报名清单");
            goal.program_id = Some(id);
        }
        self.available_races = offered;
        self.goal_due = due;
        Ok(())
    }

    fn check_route(&self, uma: u32, day: u8, warnings: &mut Vec<String>) -> Result<()> {
        if let Some(goal) = self.goal_due {
            ensure!(goal.turn == day, "goal_due 与当前回合 T{day} 不符");
            ensure!(
                (goal.condition_type == 1) == goal.program_id.is_some(),
                "goal_due 仅比赛目标须指定 program_id"
            );
        }
        let Some(route) = Route::for_uma(uma)? else {
            warnings.push(format!("台服缺少衣装 {uma} 的路线编号映射，按衣装核对目标"));
            return Ok(());
        };
        route.validate(uma, self, warnings)
    }

    fn offers(&self) -> Result<BTreeSet<u32>> {
        let offered: BTreeSet<_> = self.available_races.iter().copied().collect();
        ensure!(
            offered.len() == self.available_races.len(),
            "available_races 存在重复节目"
        );
        Ok(offered)
    }
}

impl RaceInput {
    // 校验历史时仅检查赛历、目标和名次，不能用当前适性或粉丝倒推当时的报名资格。
    fn outcome(&self, program: RaceProgram, target: Option<&Target>) -> Result<RaceRecord> {
        let day = self.turn;
        let rank = u16::from(self.result_rank);
        ensure!((1..=program.field_size).contains(&rank), "T{day} 赛果名次越界");
        let goal = if let Some(target) = target {
            ensure!(target.max_rank == 0 || rank <= target.max_rank, "T{day} 目标赛未达标");
            RaceGoal::Met
        } else {
            ensure!(program.eligible_day(day), "T{day} 的历史节目 {} 不在赛历中", program.id);
            RaceGoal::NotRequired
        };
        Ok(RaceRecord {
            day,
            program_id: program.id,
            grade: program.grade,
            rank,
            fans: 0,
            development: 0,
            goal,
        })
    }
}

impl Races {
    // 先核实路线并按已结算日重建分支。报名清单只能在行动阶段提供。
    fn restore_facts(
        &mut self,
        base: &mut BaseGame,
        day: u8,
        stage: Stage,
        home: &HomeInput,
        warnings: &mut Vec<String>,
    ) -> Result<BTreeSet<u32>> {
        home.check_route(base.uma.uma_id, day, warnings)?;
        if stage != Stage::Train {
            ensure!(
                home.goal_due.is_none() && home.available_races.is_empty(),
                "非行动阶段不能锁定报名节目"
            );
        }
        let through = if stage.after_action(day) { day } else { day - 1 };
        self.restore_results(base, &home.race_history, through)?;
        home.offers()
    }

    fn restore_results(&mut self, base: &mut BaseGame, history: &[RaceInput], through: u8) -> Result<()> {
        ensure!(
            history.windows(2).all(|pair| pair[0].turn < pair[1].turn)
                && history.iter().all(|r| (1..=through).contains(&r.turn)),
            "race_history 必须按已结算回合严格递增，最晚为 T{through}"
        );
        let mut results = history.iter().peekable();
        for day in 1..=through {
            let result = results.next_if(|r| r.turn == day);
            let targets = goals::targets(true, base.uma.uma_id, day)?;
            let selected = result.and_then(|r| targets.iter().find(|t| t.program == r.program_id));
            if targets.iter().any(|t| t.determine_race != 0) {
                let branch = selected.map_or(Branch::NoTarget, |t| Branch::Target(t.program));
                self.check_branch(true, base.uma.uma_id, day, branch)?;
                self.branches.insert(day, branch);
            } else {
                ensure!(
                    targets.is_empty() || selected.is_some(),
                    "race_history 缺少 T{day} 目标赛果"
                );
            }
            let Some(record) = result else {
                continue;
            };
            let settled = record.outcome(calendar::program(true, record.program_id)?, selected)?;
            base.uma.set_race(i32::from(day) - 1);
            self.history.push(settled);
        }
        Ok(())
    }
}

impl IslandGame {
    // 条件目标和同日自选赛可能使用同一节目，须另有实机强制赛帧证明分支生效。
    pub(crate) fn confirms_forced_race(&self, day: u8, program: u32, observed: Option<u32>) -> bool {
        if !self
            .race_history()
            .iter()
            .any(|r| r.day == day && r.program_id == program && r.goal == RaceGoal::Met)
        {
            return false;
        }
        self.race_targets(day).is_ok_and(|targets| {
            targets
                .iter()
                .any(|target| target.program == program && (target.determine_race == 0 || observed == Some(program)))
        })
    }

    pub(in crate::game) fn restore_calendar(
        &mut self,
        home: &HomeInput,
        aptitudes: Aptitudes,
        warnings: &mut Vec<String>,
    ) -> Result<()> {
        ensure!(self.taiwan_training, "在线赛事只支持台服");
        let day = self.day()?;
        let offered = self
            .races
            .restore_facts(&mut self.base, day, self.stage, home, warnings)?;
        self.set_race_aptitudes(aptitudes)?;
        if self.stage == Stage::Train {
            self.restore_entries(day, home.goal_due, offered)?;
        }
        Ok(())
    }

    fn restore_entries(&mut self, day: u8, goal: Option<GoalInput>, offered: BTreeSet<u32>) -> Result<()> {
        let program = goal.and_then(|goal| goal.program_id);
        if let Some(goal) = goal
            && goal.condition_type == 1
            && self.race_targets(day)?.iter().any(|t| t.program == goal.condition_id)
        {
            ensure!(program == Some(goal.condition_id), "T{day} 目标分支与节目号冲突");
        }
        if !self.target_branches()?.is_empty() {
            self.set_target_branch(day, program)?;
        }
        ensure!(
            self.target_today(day)? == program.is_some(),
            "T{day} 当日目标与台服赛历冲突"
        );
        if let Some(id) = program {
            self.lock_target(day, id, &offered)
        } else {
            // 服务端清单还包含出道、未胜利等项目。取交集后再由既有准入校验适性和粉丝。
            let mut optional = Vec::new();
            for id in offered {
                if self.program(id)?.eligible_day(day) {
                    optional.push(id);
                }
            }
            self.set_race_entries(day, &optional)
        }
    }

    fn lock_target(&mut self, day: u8, id: u32, offered: &BTreeSet<u32>) -> Result<()> {
        ensure!(self.race_command_enabled(), "T{day} 目标赛指令未启用");
        ensure!(offered.contains(&id), "T{day} 目标节目 {id} 不在 available_races 内");
        let candidates = self.target_programs()?;
        ensure!(
            candidates.iter().any(|&(p, _)| p == id),
            "T{day} 目标节目 {id} 与赛历冲突"
        );
        if day > 72 {
            ensure!(
                candidates.iter().filter(|(p, _)| offered.contains(p)).count() == 1,
                "T{day} URA 可报节目不唯一"
            );
        }
        // 固定目标和 URA 也要限定实际节目。目标报名与搜索共用 target_candidates。
        self.races.today.branch = Some(Branch::Target(id));
        self.races.today.offered = Some(vec![id]);
        ensure!(self.has_enough_fans()?, "T{day} 目标赛粉丝不足");
        Ok(())
    }

    pub(in crate::game) fn confirmed_program(&self, timing: Schedule, action: &Action) -> Result<u32> {
        let id = self.entry_for_schedule(timing, action)?.program.id;
        let offered = self.races.today.offered.as_ref().context("未提供服务器报名清单")?;
        ensure!(offered.binary_search(&id).is_ok(), "节目 {id} 不在服务器报名清单内");
        Ok(id)
    }
}

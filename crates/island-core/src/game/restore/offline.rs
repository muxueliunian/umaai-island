//! 台服单局离线帧接收。只投影已观察的数值，忽略请求、结果和未消费的协议字段。

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::io::BufRead;

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};

/// 整份输入的只读统计和所选回合的窗口。原值五维与上限已经过一次换算。
///
/// `historyComplete` 表示从开局至当前的历史连续。`complete` 另核对本局 78 个行动、5 个
/// 规划、29 个多选窗口和终局 13 场赛果的覆盖，不代表已同原始响应逐字段核对。
/// 未收到终局时 `finish` 为空，无法确认的历史计数和临时效果保留为空值。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameReport {
    display_only: bool,
    frames: usize,
    actions: usize,
    plans: usize,
    choices: usize,
    previews: usize,
    history_complete: bool,
    complete: bool,
    finish: Option<Finish>,
    windows: Vec<Frame>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Finish {
    stats: [u16; 5],
    limits: [u16; 5],
    pt: u32,
    fans: u32,
    #[serde(flatten)]
    totals: Totals,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Totals {
    races: Option<usize>,
    ordinary_success: Option<[u8; 5]>,
    camp_success: Option<[u8; 5]>,
    island_success: Option<u8>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Action,
    Plan,
    Choice,
    Event,
    Checkpoint,
    Race,
    Progress,
    Auxiliary,
    Finish,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Endpoint {
    Start,
    ChangeShortCut,
    CheckEvent,
    GetChoiceReward,
    Planning,
    CheckPoint,
    ExecCommand,
    ShimaTrainingExec,
    RaceEntry,
    RaceStart,
    RaceEnd,
    RaceOut,
    PioneerLive,
    PioneerComplete,
    GainSkills,
    FactorOrderLoad,
    FactorSelect,
    Finish,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Frame {
    #[serde(skip_serializing)]
    version: u8,
    #[serde(skip_serializing)]
    display_only: bool,
    #[serde(skip_serializing)]
    endpoint: Endpoint,
    seq: u64,
    day: Option<u8>,
    phase: Phase,
    pending: Option<Pending>,
    base_game: Option<Base>,
    pioneer: Option<Pioneer>,
    history: Option<History>,
}

#[derive(Deserialize, Serialize)]
struct Pending {
    event: u32,
    story: u32,
    choices: u8,
    timing: u8,
    support: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Base {
    scenario_id: u32,
    turn: u8,
    playing_state: u8,
    uma: u32,
    cards: [u32; 6],
    stats: [u16; 5],
    limits: [u16; 5],
    pt: u32,
    fans: u32,
    vital: u16,
    max_vital: u16,
    motivation: u8,
    bonds: [u8; 8],
    levels: [u8; 5],
    tucker: Tucker,
    training: Vec<u16>,
    enabled: Vec<u16>,
    disabled: Vec<u16>,
    commands: Vec<Command>,
}

#[derive(Deserialize, Serialize)]
struct Tucker {
    slot: usize,
    appeared: bool,
    unlocked: bool,
    step: u8,
}

#[derive(Deserialize, Serialize)]
struct Command {
    id: u16,
    enabled: bool,
    failure: u8,
    partners: Vec<u16>,
    hints: Vec<u16>,
    lower: Option<[i32; 6]>,
    upper: Option<[i32; 6]>,
    vital: Option<i32>,
    development: Option<u16>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Pioneer {
    points: u16,
    budget: u16,
    tickets: Option<u8>,
    thresholds: [u16; 2],
    facilities: [u16; 6],
    plan: Vec<u16>,
    house: Vec<u16>,
    pj: Vec<u16>,
    training_exec: [u8; 5],
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct History {
    complete: bool,
    ordinary_success: Option<[u8; 5]>,
    camp_success: Option<[u8; 5]>,
    island_success: Option<u8>,
    meet_day: Option<u8>,
    meet_command: Option<u16>,
    unlock_day: Option<u8>,
    races: Option<Vec<Race>>,
    specialty: Option<Vec<Specialty>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
struct Race {
    day: u8,
    program: u32,
    rank: u8,
}

#[derive(Deserialize, Serialize)]
struct Specialty {
    day: u8,
    target: u8,
    value: u16,
    story: Option<u32>,
}

impl Base {
    fn project(&mut self, day: u8, phase: Phase, pending: Option<u8>, island: Option<&Pioneer>) -> Result<usize> {
        use Phase::*;
        ensure!((1..=78).contains(&day) && self.turn == day - 1, "回合或零基索引不符");
        ensure!(self.scenario_id == crate::SCENARIO_ID, "剧本不是无人岛");
        ensure!(
            self.uma == 102902 && self.cards == [302604, 300624, 302634, 300194, 300440, 302574],
            "育成马或卡组与本局不符"
        );
        let friend = self.cards.get(self.tucker.slot).context("塔克槽位越界")?;
        ensure!(friend / 10 == 30257, "塔克槽位不符");
        ensure!(
            self.stats.iter().zip(self.limits).all(|(&v, cap)| v <= cap)
                && self.vital <= self.max_vital
                && (1..=5).contains(&self.motivation),
            "角色数值越界"
        );
        let state = self.playing_state;
        let valid = match phase {
            Action => state == 1 && island.is_some() && pending.is_none(),
            Plan => state == 35 && island.is_some_and(|p| p.plan.is_empty()) && pending.is_none(),
            Choice => matches!(state, 1 | 5) && pending.is_some_and(|n| n > 1),
            Event => pending.is_some_and(|n| n <= 1),
            Finish => day == 78 && state == 11 && pending.is_none(),
            Race => matches!(state, 2 | 4) && pending.is_none(),
            Checkpoint => state == 34 && pending.is_none(),
            Progress => pending.is_none(),
            Auxiliary => false,
        };
        ensure!(valid, "阶段与主页或待处理剧情冲突");
        if phase == Action {
            self.check_panel(island.and_then(|p| p.tickets))?;
        } else {
            // 剧情与规划响应也会携带主页，不能把其中的指令当成行动窗口。
            ensure!(self.training.is_empty(), "非行动窗口出现训练预览");
            self.commands.clear();
            self.enabled.clear();
            self.disabled.clear();
        }
        Ok(self.training.len())
    }

    fn finish(self, totals: Totals) -> Finish {
        Finish {
            stats: self.stats,
            limits: self.limits,
            pt: self.pt,
            fans: self.fans,
            totals,
        }
    }

    fn check_panel(&self, tickets: Option<u8>) -> Result<()> {
        const NORMAL: [u16; 5] = [101, 105, 102, 103, 106];
        const CAMP: [u16; 5] = [3601, 3602, 3603, 3604, 3605];
        let mut present = BTreeSet::new();
        let mut enabled = BTreeSet::new();
        for cmd in &self.commands {
            ensure!(present.insert(cmd.id), "重复的主页指令");
            if cmd.enabled {
                enabled.insert(cmd.id);
            }
        }
        ensure!(enabled.iter().eq(&self.enabled), "启用清单与主页不符");
        enabled.retain(|id| !self.disabled.contains(id));
        let slots: Vec<_> = NORMAL
            .into_iter()
            .chain(CAMP)
            .filter(|id| present.contains(id))
            .collect();
        ensure!(
            slots.is_empty() || slots == NORMAL || slots == CAMP,
            "普通或合宿五训不完整"
        );

        // 目标赛可能同时启用 401、3101，但禁用全部五训。
        if self.training.is_empty() {
            ensure!(
                enabled.contains(&401) && enabled.iter().all(|&id| id == 401 || (id == 3101 && !slots.is_empty())),
                "缺少完整训练或仅比赛窗口"
            );
            return Ok(());
        }
        let mut expected = slots;
        ensure!(
            !expected.is_empty() && expected.iter().all(|id| enabled.contains(id)),
            "五训存在禁用项"
        );
        if expected == NORMAL && enabled.contains(&3101) && tickets.is_some_and(|n| n > 0) {
            expected.push(3101);
        }
        ensure!(self.training == expected, "训练预览与五训、岛训券或禁用状态不符");
        Ok(())
    }
}

#[derive(Default)]
struct Timeline {
    seq: u64,
    day: u8,
    last_action: u8,
    last_plan: u8,
    races: Vec<Race>,
}

impl Timeline {
    fn advance(&mut self, seq: u64, day: Option<u8>, phase: Phase, endpoint: Endpoint) -> Result<bool> {
        ensure!(seq > self.seq, "帧序号重复或倒退");
        ensure!(self.seq == 0 || endpoint != Endpoint::Start, "重复开局");
        let mut continuous = seq - self.seq == 1 && (self.seq != 0 || endpoint == Endpoint::Start);
        self.seq = seq;
        if let Some(day) = day {
            ensure!(day >= self.day, "回合倒退");
            continuous &= day - self.day <= 1;
            self.day = day;
            if phase == Phase::Action {
                ensure!(day > self.last_action, "重复行动窗口");
                self.last_action = day;
            } else if phase == Phase::Plan {
                ensure!(
                    matches!(day, 3 | 12 | 24 | 36 | 48) && day > self.last_plan,
                    "规划窗口重复或日期不符"
                );
                self.last_plan = day;
            }
        }
        Ok(continuous)
    }

    fn check_races(&mut self, races: &[Race], endpoint: Endpoint) -> Result<()> {
        let appended = endpoint == Endpoint::RaceEnd;
        ensure!(
            races.starts_with(&self.races) && races.len() == self.races.len() + usize::from(appended),
            "赛果历史被改写或结算时点不符"
        );
        if appended {
            let race = races.last().context("缺少本次赛果")?;
            ensure!(race.day == self.day, "新增赛果与当前回合不符");
            self.races.push(*race);
        }
        Ok(())
    }
}

impl History {
    fn checked_races(&self, day: Option<u8>, phase: Phase) -> Result<Option<&[Race]>> {
        let Some(races) = self.races.as_deref() else {
            return Ok(None);
        };
        ensure!(
            races.windows(2).all(|pair| pair[0].day < pair[1].day)
                && races
                    .iter()
                    .all(|r| (1..=78).contains(&r.day) && r.program > 0 && (1..=18).contains(&r.rank)),
            "赛果回合、节目或名次无效"
        );
        if let Some(day) = day {
            let past = |d: u8| d > 0 && (d < day || (d == day && phase != Phase::Action));
            ensure!(
                self.meet_day.is_none_or(past)
                    && self.unlock_day.is_none_or(|d| (1..=day).contains(&d))
                    && races.iter().all(|r| past(r.day)),
                "历史包含尚未发生的事件"
            );
            // 已观察的训练后效果可能从次日生效，不能把它当成当日行动面板加成。
            ensure!(
                self.specialty.as_ref().is_none_or(|effects| effects
                    .iter()
                    .all(|e| e.day == day || (phase != Phase::Action && e.day == day + 1))),
                "临时效果不属于当前窗口"
            );
        }
        let intact = self.complete
            && self.ordinary_success.is_some()
            && self.camp_success.is_some()
            && self.island_success.is_some()
            && self.specialty.is_some();
        Ok(intact.then_some(races))
    }

    fn totals(self) -> Totals {
        Totals {
            races: self.races.map(|r| r.len()),
            ordinary_success: self.ordinary_success,
            camp_success: self.camp_success,
            island_success: self.island_success,
        }
    }
}

impl Frame {
    fn project(&mut self, timeline: &mut Timeline, intact: &mut bool) -> Result<(Phase, usize)> {
        use Phase::*;
        ensure!(self.version == 1 && self.display_only, "仅支持第一版只读帧");
        let source_ok = match self.endpoint {
            Endpoint::Start => self.day == Some(1) && self.phase == Event,
            Endpoint::Finish => self.phase == Finish,
            Endpoint::GetChoiceReward | Endpoint::FactorOrderLoad | Endpoint::FactorSelect => self.phase == Auxiliary,
            Endpoint::RaceStart | Endpoint::RaceEnd => self.phase == Race,
            _ => !matches!(self.phase, Auxiliary | Finish),
        };
        ensure!(source_ok, "端点与阶段不符");
        let previews = if let Some(base) = &mut self.base_game {
            let day = self.day.context("缺少回合")?;
            base.project(
                day,
                self.phase,
                self.pending.as_ref().map(|p| p.choices),
                self.pioneer.as_ref(),
            )?
        } else {
            ensure!(
                self.day.is_none()
                    && self.pending.is_none()
                    && (matches!(self.phase, Auxiliary | Progress)
                        || (self.phase == Race && self.endpoint == Endpoint::RaceStart)),
                "缺少人物段或待处理剧情异常"
            );
            0
        };
        *intact &= timeline.advance(self.seq, self.day, self.phase, self.endpoint)?;
        let races = self
            .history
            .as_ref()
            .map(|h| h.checked_races(self.day, self.phase))
            .transpose()?
            .flatten();
        if let Some(races) = races.filter(|_| *intact) {
            timeline.check_races(races, self.endpoint)?;
        } else {
            *intact = false;
            self.history = None;
        }
        Ok((self.phase, previews))
    }

    fn finish(self) -> Result<Finish> {
        let totals = self.history.map(History::totals).unwrap_or_default();
        Ok(self.base_game.context("缺少终局状态")?.finish(totals))
    }
}

impl FrameReport {
    fn record(&mut self, mut frame: Frame, timeline: &mut Timeline, day: Option<u8>) -> Result<()> {
        ensure!(self.finish.is_none(), "终局后仍有输入");
        let (phase, previews) = frame.project(timeline, &mut self.history_complete)?;
        self.frames += 1;
        self.previews += previews;
        match phase {
            Phase::Action => self.actions += 1,
            Phase::Plan => self.plans += 1,
            Phase::Choice => self.choices += 1,
            Phase::Finish => {
                let finish = frame.finish()?;
                self.complete = self.history_complete
                    && self.actions == 78
                    && self.plans == 5
                    && self.choices == 29
                    && finish.totals.races == Some(13);
                self.finish = Some(finish);
                return Ok(());
            }
            _ => return Ok(()),
        }
        if frame.day == day {
            self.windows.push(frame);
        }
        Ok(())
    }
}

/// 逐行读取第一版离线 JSONL。按整个输入汇总，指定 1–78 的游戏回合时保留该日行动、计划和多选窗口。
///
/// 窗口只含当帧可见字段。缺少开局或历史中断后，后续窗口不再使用派生历史。
/// 空输入、序号或回合倒退、阶段冲突和格式错误均返回错误，诊断不回显原文。
pub fn inspect_frames(input: impl BufRead, day: Option<u8>) -> Result<FrameReport> {
    ensure!(day.is_none_or(|d| (1..=78).contains(&d)), "游戏回合须为 1 至 78");
    let mut report = FrameReport {
        display_only: true,
        frames: 0,
        actions: 0,
        plans: 0,
        choices: 0,
        previews: 0,
        history_complete: true,
        complete: false,
        finish: None,
        windows: Vec::new(),
    };
    let mut timeline = Timeline::default();
    for (i, line) in input.lines().enumerate() {
        let n = i + 1;
        let text = line.map_err(|_| anyhow!("第 {n} 行读取失败"))?;
        let frame: Frame = serde_json::from_str(&text).map_err(|_| anyhow!("第 {n} 行格式不符"))?;
        report
            .record(frame, &mut timeline, day)
            .with_context(|| format!("第 {n} 行"))?;
    }
    ensure!(report.frames > 0, "离线帧为空");
    Ok(report)
}

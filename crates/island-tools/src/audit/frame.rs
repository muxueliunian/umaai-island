//! 逐日校验协议。只有行动前状态和 context 能进入面板复算。

use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use island_core::{Action, IslandData, IslandGame, PanelContext, PanelInput, TrainingPreview};
use serde::{Deserialize, Serialize};
use umasim::game::Game;

use super::optional;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    pub turn: u8,
    stage: String,
    action: u16,
    before: State,
    after: State,
    // 允许显式 null，省略键必须报错。
    #[serde(deserialize_with = "Option::deserialize")]
    context: Option<PanelContext>,
    #[serde(deserialize_with = "Option::deserialize")]
    panels: Option<Vec<Panel>>,
    #[serde(default, deserialize_with = "optional")]
    race_result: Option<Race>,
    #[serde(default, deserialize_with = "optional")]
    tucker_event: Option<Event>,
    #[serde(rename = "rest_outcome", default, deserialize_with = "optional")]
    _rest: Option<Rest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Race {
    program_id: u32,
    grade: u16,
    rank: u16,
    fans_gained: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    event_id: u32,
    choice: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rest {
    #[serde(rename = "vital")]
    _vital: i32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Construction {
    #[serde(deserialize_with = "Option::deserialize")]
    period: Option<u8>,
    facilities: [u16; 6],
    #[serde(rename = "points")]
    _points: u32,
    tickets: u8,
    #[serde(deserialize_with = "Option::deserialize")]
    last_result: Option<(u8, u8)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    five_status: [i32; 5],
    five_status_limit: [i32; 5],
    vital: i32,
    max_vital: i32,
    motivation: i32,
    #[serde(rename = "skill_pt")]
    _skill_pt: u32,
    fans: u32,
    construction: Construction,
}

impl State {
    fn validate(&self, data: &IslandData, day: u8, after: bool) -> Result<()> {
        ensure!(
            self.max_vital > 0 && (0..=self.max_vital).contains(&self.vital),
            "体力越界"
        );
        ensure!((1..=5).contains(&self.motivation), "干劲越界");
        for (value, limit) in self.five_status.into_iter().zip(self.five_status_limit) {
            ensure!((0..=limit).contains(&value), "五维或上限越界");
        }
        let build = &self.construction;
        data.upgrade_options(&build.facilities)?;
        ensure!(build.tickets <= 3, "岛训券越界");
        if let Some((period, result)) = build.last_result {
            ensure!((1..=5).contains(&period) && (1..=2).contains(&result), "评价越界");
        }
        // 评价日的行动后记录可能在发奖前或发奖后采集。
        let completed = build.last_result.map_or(0, |(p, _)| p);
        let earliest = ((day - 1) / 12).min(5);
        let latest = if after { (day / 12).min(5) } else { earliest };
        ensure!((earliest..=latest).contains(&completed), "评价与回合不符");
        ensure!(
            build.period == (completed < 5).then_some(completed + 1),
            "期次与评价不符"
        );
        Ok(())
    }

    fn input(self, turn: u8, context: PanelContext) -> PanelInput {
        PanelInput {
            turn,
            five_status: self.five_status,
            five_status_limit: self.five_status_limit,
            vital: self.vital,
            max_vital: self.max_vital,
            motivation: self.motivation,
            fans: self.fans,
            facilities: self.construction.facilities,
            tickets: self.construction.tickets,
            last_result: self.construction.last_result,
            context,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Panel {
    command_id: u16,
    five_status: [u32; 5],
    skill_pt: u32,
    vital: i32,
    failure_rate: u8,
    development: u16,
}

struct Comparison<P, A> {
    predicted: P,
    actual: A,
}

// 只有整帧校验和复算成功后才交给统计。缺测时面板组为空，仍可包含赛果。
pub(super) struct Observation {
    fans: Option<Comparison<u32, Race>>,
    panels: Vec<Comparison<TrainingPreview, Panel>>,
}

impl Frame {
    fn complete(&self, game: &IslandGame) -> Result<bool> {
        let mut five = BTreeSet::new();
        for slot in 0..5 {
            five.insert(Action::Train(slot).command_id(self.turn)?.context("缺少训练指令")?);
        }
        let camp = five.contains(&3601);
        // 仅在 URA 查询确定的赛日，不从职业赛历推测未记录的目标分支。
        if self.turn > 72 {
            let race_day = game.uma().is_race_turn(i32::from(self.turn) - 1);
            ensure!(race_day == (self.action == 401), "行动与 URA 赛日不符");
        }
        let island = (3..=72).contains(&self.turn) && !camp && self.before.construction.tickets > 0;
        let training = |id: u16| five.contains(&id) || (id == 3101 && island);
        let action = match self.action {
            301 | 390 | 701 => !camp,
            3606 => camp,
            401 => true,
            801 => !camp || self.turn > 72,
            id => training(id),
        };
        ensure!(action, "指令 {} 与当日模式冲突", self.action);
        let mut seen = BTreeSet::new();
        for panel in self.panels.as_deref().unwrap_or_default() {
            let id = panel.command_id;
            ensure!(training(id), "面板指令 {id} 与当日模式冲突");
            ensure!(seen.insert(id), "重复面板指令 {id}");
            ensure!(panel.failure_rate <= 100, "面板指令 {id} 失败率越界");
        }
        Ok(five.is_subset(&seen) && (self.action != 3101 || seen.contains(&3101)))
    }

    pub(super) fn predict(self, game: &IslandGame, data: &IslandData) -> Result<Observation> {
        ensure!(self.stage == "Train", "stage 必须为 Train");
        self.before.validate(data, self.turn, false).context("before")?;
        self.after.validate(data, self.turn, true).context("after")?;
        let complete = self.complete(game)?;
        if let Some(event) = self.tucker_event {
            ensure!(event.event_id > 0 && event.choice > 0, "塔克事件号或选项越界");
        }
        let fans = if let Some(race) = self.race_result {
            ensure!(self.action == 401, "赛果对应的行动必须是比赛");
            let program = game.program(race.program_id)?;
            ensure!(program.grade == race.grade, "赛事 {} 档位不符", race.program_id);
            ensure!((1..=program.field_size).contains(&race.rank), "比赛名次越界");
            Some(Comparison {
                predicted: game.race_fans_preview(self.turn, race.program_id)?,
                actual: race,
            })
        } else {
            None
        };
        let mut panels = Vec::new();
        if let Some(context) = self.context {
            let input = self.before.input(self.turn, context);
            if complete {
                for actual in self.panels.context("缺少面板")? {
                    let id = actual.command_id;
                    let predicted = game
                        .panel_preview(&input, id)
                        .with_context(|| format!("面板指令 {id}"))?;
                    panels.push(Comparison { predicted, actual });
                }
            } else {
                game.validate_panel_input(&input)?;
            }
        }
        Ok(Observation { fans, panels })
    }
}

#[derive(Default, Serialize)]
pub(super) struct Stats {
    skipped_frames: u64,
    mismatched_panels: u64,
    five_status: [Errors; 5],
    skill_pt: Errors,
    vital: Errors,
    failure_rate: Errors,
    development: Errors,
    fans_gained: Errors,
    fans_gained_winners: Errors,
}

impl Stats {
    pub(super) fn observe(&mut self, observation: Observation) {
        if let Some(fans) = observation.fans {
            self.fans_gained.add(fans.predicted, fans.actual.fans_gained);
            if fans.actual.rank == 1 {
                self.fans_gained_winners.add(fans.predicted, fans.actual.fans_gained);
            }
        }
        if observation.panels.is_empty() {
            self.skipped_frames += 1;
        }
        for panel in observation.panels {
            self.record(panel.predicted, panel.actual);
        }
    }

    fn record(&mut self, preview: TrainingPreview, actual: Panel) {
        let gain = |i: usize| i64::from(preview.lower[i]) + i64::from(preview.upper[i]);
        // 各项均须入账，不能在首个差异处短路。
        let mut mismatched = false;
        for (i, error) in self.five_status.iter_mut().enumerate() {
            mismatched |= error.add(gain(i), actual.five_status[i]);
        }
        mismatched |= self.skill_pt.add(gain(5), actual.skill_pt);
        mismatched |= self.vital.add(preview.vitality, actual.vital);
        mismatched |= self.failure_rate.add(preview.failure_rate, actual.failure_rate);
        mismatched |= self.development.add(preview.development, actual.development);
        self.mismatched_panels += u64::from(mismatched);
    }
}

#[derive(Default, Clone, Copy, Serialize)]
#[serde(into = "Metric")]
struct Errors {
    n: u64,
    total: u128,
    max: u64,
}

impl Errors {
    fn add(&mut self, predicted: impl Into<i64>, actual: impl Into<i64>) -> bool {
        let error = predicted.into().abs_diff(actual.into());
        self.n += 1;
        self.total += u128::from(error);
        self.max = self.max.max(error);
        error != 0
    }
}

#[derive(Serialize)]
struct Metric {
    n: u64,
    mae: Option<f64>,
    max: Option<u64>,
}

impl From<Errors> for Metric {
    fn from(errors: Errors) -> Self {
        let n = errors.n;
        Self {
            n,
            mae: (n > 0).then(|| errors.total as f64 / n as f64),
            max: (n > 0).then_some(errors.max),
        }
    }
}

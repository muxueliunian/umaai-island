//! 先恢复并核验可执行根，再获取真实候选和统计。一次请求只创建一个搜索器。

use std::time::Instant;

use anyhow::{Context, Result, ensure};
use island_ai::pioneer::{self, PioneerDecision};
use island_core::game::restore::{ObservedPanel, OnlineFrame, PlanningInput};
use island_core::{Action, BuildPlan, IslandConfig, IslandGame, IslandSearchTrainer, IslandTrainer};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use umaai::protocol::DecisionEnvelope;
use umaai_core::Data;
use umasim::game::{Game, Trainer};

use super::{Engine, Failure, Kind};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Correlation {
    chara_epoch: u64,
    turn: u8,
    stage: String,
    decision_seq: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    seed: u64,
    search_n: usize,
    darc: bool,
    verify_panels: Option<bool>,
    min_race_aptitude: Option<u8>,
    plan_coarse_n: Option<usize>,
    plan_coarse_keep: Option<usize>,
}

#[derive(Deserialize)]
struct Request {
    correlation: Correlation,
    search: Search,
    observed_panels: Option<Vec<ObservedPanel>>,
    planning: Option<PlanningInput>,
    #[serde(flatten)]
    frame: OnlineFrame,
}

impl Request {
    fn configure(&self, plan: bool, mut config: IslandConfig) -> Result<IslandConfig, Failure> {
        let c = &self.correlation;
        if c.chara_epoch == 0
            || c.decision_seq == 0
            || !(1..=78).contains(&c.turn)
            || c.turn != self.frame.state.turn
            || c.stage != if plan { "plan" } else { "train" }
        {
            return Err(Failure::invalid("correlation 的局号、回合、阶段或序号不合法"));
        }
        if plan != self.planning.is_some() || plan == self.observed_panels.is_some() {
            return Err(Failure::invalid("planning、observed_panels 与命令不匹配"));
        }
        let options = &self.search;
        if options.verify_panels == Some(false) || (!plan && options.verify_panels != Some(true)) {
            return Err(Failure::invalid("行动请求必须启用 verify_panels"));
        }
        if options.search_n > 4096
            || options.plan_coarse_n.is_some_and(|v| !(1..=4096).contains(&v))
            || options.plan_coarse_keep.is_some_and(|v| !(1..=512).contains(&v))
            || options.min_race_aptitude.is_some_and(|v| !(1..=8).contains(&v))
        {
            return Err(Failure::invalid("搜索预算、粗筛参数或适性门槛越界"));
        }
        if self.frame.state.value_scale != "displayed" {
            return Err(Failure::invalid("value_scale 必须为 displayed"));
        }
        config.search.search_n = options.search_n;
        config.search.darc_enabled = options.darc;
        if let Some(n) = options.plan_coarse_n {
            config.search.plan_coarse_n = n;
        }
        if let Some(keep) = options.plan_coarse_keep {
            config.search.plan_coarse_keep = keep;
        }
        if let Some(min) = options.min_race_aptitude {
            config.min_race_aptitude = min;
        }
        Ok(config)
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WireAction {
    Train {
        slot: u8,
        command_id: u16,
    },
    IslandTrain {
        command_id: u16,
    },
    Rest {
        command_id: u16,
    },
    Outing {
        command_id: u16,
    },
    CampOuting {
        command_id: u16,
    },
    TuckerOuting {
        command_id: u16,
    },
    Clinic {
        command_id: u16,
    },
    Race {
        race_kind: &'static str,
        command_id: u16,
        program_id: u32,
    },
}

impl WireAction {
    fn resolve(game: &IslandGame, action: &Action, turn: u8) -> Result<Self> {
        let command_id = action.command_id(turn)?.context("行动候选缺少指令号")?;
        Ok(match *action {
            Action::Train(slot) => Self::Train { slot, command_id },
            Action::IslandTrain => Self::IslandTrain { command_id },
            Action::Rest => Self::Rest { command_id },
            Action::Outing => Self::Outing { command_id },
            Action::CampOuting => Self::CampOuting { command_id },
            Action::TuckerOuting => Self::TuckerOuting { command_id },
            Action::Clinic => Self::Clinic { command_id },
            Action::Race | Action::TargetRace | Action::FinalRace => Self::Race {
                race_kind: match action {
                    Action::TargetRace => "target",
                    Action::FinalRace => "final",
                    _ => "optional",
                },
                command_id,
                program_id: game.online_race_program(action)?,
            },
            Action::Plan(_) => anyhow::bail!("行动候选中出现建设计划"),
        })
    }
}

#[derive(Clone, Copy, Default, Serialize)]
struct Score {
    mean_score: Option<f64>,
    samples: u32,
}

struct Selection {
    index: usize,
    source: &'static str,
    kept: usize,
    scores: Vec<Score>,
    terminal: Vec<[f64; 6]>,
}

// 仅供终端显示的附加信息，与小黑板信封的候选按行对齐，不改变两个 JSON 协议。
pub(crate) enum FrameStats {
    None,
    Actions(Vec<[f64; 6]>),
    Plans {
        plans: Vec<BuildPlan>,
        cost: u32,
        remaining: u32,
    },
}

pub(crate) struct FrameOutput {
    pub(crate) payload: Value,
    pub(crate) stats: FrameStats,
}

impl From<Value> for FrameOutput {
    fn from(payload: Value) -> Self {
        Self {
            payload,
            stats: FrameStats::None,
        }
    }
}

fn choose(game: &IslandGame, actions: &[Action], config: IslandConfig, seed: u64) -> Result<Selection> {
    ensure!(!actions.is_empty(), "候选为空");
    let mut decision = StdRng::seed_from_u64(seed);
    let mut scores = vec![Score::default(); actions.len()];
    let mut terminal = Vec::new();
    let (index, source, kept) = if actions.len() == 1 {
        (0, "forced_single", 1)
    } else if config.search.search_n == 0 {
        let i = IslandTrainer::new(config).select_action(game, actions, &mut decision)?;
        (i, "baseline", actions.len())
    } else {
        let trainer = IslandSearchTrainer::new(config)?;
        let output = trainer.search_root(game, actions, &mut decision)?;
        let chosen = *output.actions.get(output.best_action_idx).context("精搜下标越界")?;
        ensure!(
            output.actions.len() == output.action_results.len()
                && output.actions.len() == output.terminal_results.len(),
            "精搜结果数量不匹配"
        );
        // 精搜按原候选下标回填，不能把终局统计的位置当成动作编号。
        if !matches!(actions.first(), Some(Action::Plan(_))) {
            terminal.resize(actions.len(), [0.0; 6]);
            for (&i, stats) in output.actions.iter().zip(&output.terminal_results) {
                *terminal.get_mut(i).context("终局统计下标越界")? = [
                    stats.speed.mean(),
                    stats.stamina.mean(),
                    stats.power.mean(),
                    stats.guts.mean(),
                    stats.wisdom.mean(),
                    stats.pt.mean(),
                ];
            }
        }
        for (&i, result) in output.actions.iter().zip(&output.action_results) {
            let score = scores.get_mut(i).context("候选映射越界")?;
            ensure!(result.count() > 0 && result.mean().is_finite(), "候选没有有效采样");
            *score = Score {
                mean_score: Some(result.mean()),
                samples: result.count(),
            };
        }
        (chosen, "search", output.actions.len())
    };
    ensure!(index < actions.len(), "中选下标越界");
    Ok(Selection {
        index,
        source,
        kept,
        scores,
        terminal,
    })
}

struct Decision {
    response: Value,
    actions: Vec<Action>,
    pick: Selection,
}

impl Engine {
    pub(super) fn decide(&self, body: Value, plan: bool) -> Result<Value, Failure> {
        let req: Request = serde_json::from_value(body)?;
        let config = req.configure(plan, self.config.clone())?;
        let input = PioneerDecision {
            frame: req.frame,
            planning: req.planning,
            observed_panels: req.observed_panels,
        };
        Ok(self
            .evaluate(&input, config, req.search.seed, |_, _, _| Ok(()))?
            .response)
    }

    pub(crate) fn plugin_decision(
        &self,
        value: &Value,
        game_id: u64,
        ready: impl FnOnce(&IslandGame, &PioneerDecision, &[Action]) -> Result<()>,
    ) -> Result<FrameOutput, Failure> {
        let input = pioneer::decode(value, &self.data).map_err(|e| Failure::invalid(format!("{e:#}")))?;
        let decision = self.evaluate(&input, self.config.clone(), self.base.sim.seed, ready)?;
        Ok(decision.envelope(game_id, &input)?)
    }

    fn evaluate(
        &self,
        req: &PioneerDecision,
        config: IslandConfig,
        seed: u64,
        ready: impl FnOnce(&IslandGame, &PioneerDecision, &[Action]) -> Result<()>,
    ) -> Result<Decision, Failure> {
        let start = Instant::now();
        let root = req
            .frame
            .restore(req.planning.as_ref(), &self.base, &config, self.data.clone(), seed)?;
        if let Some(observed) = &req.observed_panels {
            let diff = root.verify_panels(observed)?;
            if !diff.is_empty() {
                return Err(Failure {
                    kind: Kind::PanelMismatch,
                    message: format!("训练面板有 {} 项偏差，已阻止搜索", diff.len()),
                    details: json!({"checked": observed.len(), "mismatches": diff}),
                });
            }
        }
        let game = root.game();
        let actions = game.list_actions().map_err(Failure::conflict)?;
        ready(game, req, &actions)?;
        let choose_root = || choose(game, &actions, config, seed);
        let pick = self.pool.install(choose_root)?;
        let i = pick.index;
        let diagnostics = json!({"elapsed_ms": start.elapsed().as_millis(), "warnings": root.warnings});
        let mut response = json!({"decision_source": pick.source, "diagnostics": diagnostics});
        if let Some(planning) = &req.planning {
            let Action::Plan(plan) = &actions[i] else {
                return Err(Failure::new(Kind::InternalError, "规划搜索未返回计划"));
            };
            planning
                .validate_plan(plan, &self.data, &req.frame.construction.facilities)
                .map_err(Failure::conflict)?;
            let targets = plan
                .targets()
                .iter()
                .enumerate()
                .map(|(k, &target)| json!({"priority": k + 1, "facility_id": target / 100, "target_state_id": target}))
                .collect::<Vec<_>>();
            response["targets"] = json!(targets);
            let diag = &mut response["diagnostics"];
            diag["raw_candidates"] = json!(actions.len());
            diag["coarse_kept"] = json!(pick.kept);
            diag["chosen_mean_score"] = json!(pick.scores[i].mean_score);
        } else {
            let mut candidates = Vec::with_capacity(actions.len());
            for (action, score) in actions.iter().zip(&pick.scores) {
                let wire = WireAction::resolve(game, action, req.frame.state.turn).map_err(Failure::conflict)?;
                let mut row = json!(score);
                row["action"] = json!(wire);
                candidates.push(row);
            }
            response["action"] = candidates[i]["action"].clone();
            response["panel_verify"] =
                json!({"checked": req.observed_panels.as_ref().map_or(0, Vec::len), "mismatches": []});
            let diag = &mut response["diagnostics"];
            diag["candidate_count"] = json!(actions.len());
            diag["chosen_index"] = json!(i);
            diag["candidates"] = Value::Array(candidates);
        }
        Ok(Decision { response, actions, pick })
    }
}

impl Decision {
    fn envelope(mut self, game_id: u64, input: &PioneerDecision) -> Result<FrameOutput> {
        let day = input.frame.state.turn;
        let mut plans = Vec::new();
        let index = self.pick.index;
        let plan = matches!(self.actions[index], Action::Plan(_));
        let winner = self.pick.scores[index];
        let mut scores = Vec::new();
        let mut descriptions = Vec::new();
        let mut selected = None;
        for (i, (action, score)) in self.actions.iter().zip(&self.pick.scores).enumerate() {
            // 规划空间大，只展示精搜保留的计划。基策无采样时只展示中选计划。
            if plan && i != index && score.samples == 0 {
                continue;
            }
            if i == index {
                selected = Some(scores.len());
            }
            if let Action::Plan(plan) = action {
                plans.push(*plan);
            }
            scores.push(score.mean_score);
            descriptions.push(action_label(action)?);
        }
        self.response["single_mode_chara_id"] = json!(game_id);
        self.response["source"] = json!(self.pick.source);
        let action_index = selected.context("中选动作未进入展示候选")?;
        let stats = if let Some(planning) = &input.planning {
            let winner = plans.get(action_index).context("中选计划下标越界")?;
            let cost = winner.targets().iter().try_fold(0u32, |sum, target| {
                let edge = planning
                    .legal_upgrades
                    .iter()
                    .find(|e| e.target_state_id == *target)
                    .context("缺少已校验的升级边")?;
                sum.checked_add(edge.cost).context("计划费用溢出")
            })?;
            let remaining = planning.planning_cost.checked_sub(cost).context("计划费用超出预算")?;
            FrameStats::Plans { plans, cost, remaining }
        } else {
            FrameStats::Actions(self.pick.terminal)
        };
        let payload = DecisionEnvelope {
            turn: i32::from(day) - 1,
            scenario: island_ai::SCENARIO_KEY,
            decision_kind: if plan { "plan" } else { "train" },
            action_index,
            score: winner.mean_score.unwrap_or(0.0),
            candidate_scores: &scores,
            candidate_descriptions: &descriptions,
            candidate_n: i64::from(winner.samples),
            scenario_extra: self.response,
        }
        .to_json();
        Ok(FrameOutput { payload, stats })
    }
}

fn action_label(action: &Action) -> Result<String> {
    match action {
        Action::Train(slot) => Ok(format!("{}训练", Data::get()?.consts.train_name(usize::from(*slot)))),
        Action::Plan(plan) => {
            let labels = plan
                .targets()
                .iter()
                .copied()
                .map(crate::target_label)
                .collect::<Result<Vec<_>>>()?;
            Ok(labels.join(" → "))
        }
        _ => Ok(action.to_string()),
    }
}

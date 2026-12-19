//! 先恢复并核验可执行根，再获取真实候选和统计。一次请求只创建一个搜索器。

use std::time::Instant;

use anyhow::{Context, Result, ensure};
use island_core::game::restore::{ObservedPanel, OnlineFrame, PlanningInput};
use island_core::{Action, IslandConfig, IslandGame, IslandSearchTrainer, IslandTrainer};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
}

fn choose(game: &IslandGame, actions: &[Action], config: IslandConfig, seed: u64) -> Result<Selection> {
    ensure!(!actions.is_empty(), "候选为空");
    let mut decision = StdRng::seed_from_u64(seed);
    let mut scores = vec![Score::default(); actions.len()];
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
            output.actions.len() == output.action_results.len(),
            "精搜结果数量不匹配"
        );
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
    Ok(Selection { index, source, kept, scores })
}

impl Engine {
    pub(super) fn decide(&self, body: Value, plan: bool) -> Result<Value, Failure> {
        let start = Instant::now();
        let req: Request = serde_json::from_value(body)?;
        let config = req.configure(plan, self.config.clone())?;
        let seed = req.search.seed;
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
            for (action, score) in actions.iter().zip(pick.scores) {
                let wire = WireAction::resolve(game, action, req.correlation.turn).map_err(Failure::conflict)?;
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
        Ok(response)
    }
}

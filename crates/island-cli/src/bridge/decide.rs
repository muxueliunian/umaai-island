//! 先恢复并核验可执行根，再获取真实候选和统计。一次请求只创建一个搜索器。

mod event;
mod reuse;

use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use island_ai::pioneer::{self, PioneerDecision};
use island_core::game::restore::{ObservedPanel, OnlineFrame, OnlineRoot, PlanningInput};
use island_core::search::IslandTerminalStats;
use island_core::{Action, BuildPlan, IslandConfig, IslandGame, IslandSearchTrainer, IslandTrainer, Stage};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use umaai::protocol::DecisionEnvelope;
use umaai_core::Data;
use umasim::game::{Game, Trainer};
use umasim::search::SearchOutput;

use super::{Engine, Failure, Kind};
use crate::luck::{self, Observation};
pub(crate) use reuse::RecentDecision;
use reuse::{Online, SearchRoot};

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
    // v1 保留必填布尔字段，单次无状态决策不启用自博弈风险重排。
    #[serde(rename = "darc")]
    _darc: bool,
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

#[derive(Clone)]
struct Selection {
    index: usize,
    source: &'static str,
    kept: usize,
    scores: Vec<Score>,
    terminal: Vec<[f64; 6]>,
    official: Option<f64>,
    observation: Option<Arc<Observation>>,
    reused: bool,
}

impl Selection {
    fn direct(index: usize, count: usize, source: &'static str) -> Result<Self> {
        ensure!(index < count, "中选下标越界");
        Ok(Self {
            index,
            source,
            kept: count,
            scores: vec![Score::default(); count],
            terminal: Vec::new(),
            official: None,
            observation: None,
            reused: false,
        })
    }

    fn searched(output: SearchOutput<usize, IslandTerminalStats>, count: usize, panel: bool) -> Result<Self> {
        let chosen = *output.actions.get(output.best_action_idx).context("精搜下标越界")?;
        ensure!(
            output.actions.len() == output.action_results.len()
                && output.actions.len() == output.terminal_results.len(),
            "精搜结果数量不匹配"
        );
        let mut pick = Self::direct(chosen, count, "search")?;
        pick.kept = output.actions.len();
        if panel {
            pick.terminal.resize(count, [0.0; 6]);
        }
        // 精搜按原候选下标回填，不能把终局统计的位置当成动作编号。
        for ((&i, result), stats) in output
            .actions
            .iter()
            .zip(&output.action_results)
            .zip(&output.terminal_results)
        {
            let score = pick.scores.get_mut(i).context("候选映射越界")?;
            ensure!(result.count() > 0 && result.mean().is_finite(), "候选没有有效采样");
            *score = Score {
                mean_score: Some(result.mean()),
                samples: result.count(),
            };
            if i == chosen {
                let official = stats.official_score.mean();
                ensure!(
                    stats.official_score.count() > 0 && official.is_finite(),
                    "没有终局官方评分"
                );
                pick.official = Some(official);
            }
            if panel {
                pick.terminal[i] = [
                    stats.speed.mean(),
                    stats.stamina.mean(),
                    stats.power.mean(),
                    stats.guts.mean(),
                    stats.wisdom.mean(),
                    stats.pt.mean(),
                ];
            }
        }
        Ok(pick)
    }

    fn choose(game: &IslandGame, actions: &[Action], config: IslandConfig, seed: u64, online: bool) -> Result<Self> {
        ensure!(!actions.is_empty(), "候选为空");
        let mut decision = StdRng::seed_from_u64(seed);
        if actions.len() == 1 {
            return Selection::direct(0, 1, "forced_single");
        }
        if config.search.search_n == 0 {
            let i = IslandTrainer::new(config).select_action(game, actions, &mut decision)?;
            return Selection::direct(i, actions.len(), "baseline");
        }
        let trainer = IslandSearchTrainer::new(config)?;
        if !online {
            let output = trainer.search_root(game, actions, &mut decision)?;
            return Selection::searched(output, actions.len(), false);
        }
        let search = trainer.search_online(game, actions, &mut decision)?;
        let observation = if search.recheck.samples_per_action() == 0 {
            None
        } else {
            Some(Observation::new(
                game,
                actions,
                &search.output,
                search.hand_index,
                search.recheck,
            )?)
        };
        let panel = !matches!(actions.first(), Some(Action::Plan(_)));
        let mut pick = Selection::searched(search.output, actions.len(), panel)?;
        pick.observation = observation.map(Arc::new);
        Ok(pick)
    }

    // 规划只展示进入精搜的计划，零预算时只展示基策选择。行动和事件保留完整原序。
    fn visible(&self, plan: bool) -> impl Iterator<Item = usize> + '_ {
        (0..self.scores.len()).filter(move |&i| !plan || i == self.index || self.scores[i].samples > 0)
    }

    // 基策在估值层比较完整区间，终端不能单凭展示的下界判断并列。
    fn event_leaders(&self, baseline: &[usize]) -> Result<Vec<usize>> {
        let winner = self.scores.get(self.index).context("事件中选下标越界")?;
        if winner.mean_score.is_none() {
            return Ok(baseline.to_vec());
        }
        Ok(self
            .scores
            .iter()
            .enumerate()
            .filter_map(|(i, row)| (row.samples == winner.samples && row.mean_score == winner.mean_score).then_some(i))
            .collect())
    }

    fn publish(
        self,
        day: u8,
        kind: &'static str,
        mut extra: Value,
        descriptions: Vec<String>,
        stats: FrameStats,
    ) -> Result<PluginResult> {
        self.forecast(&mut extra)?;
        if self.reused && self.source == "search" {
            extra["diagnostics"]["search_reused"] = json!(true);
        }
        if kind == "event" {
            extra["diagnostics"]["candidates"] = json!(self.scores);
        }
        let mut selected = None;
        let mut scores = Vec::with_capacity(descriptions.len());
        for i in self.visible(kind == "plan") {
            if i == self.index {
                selected = Some(scores.len());
            }
            scores.push(self.scores[i].mean_score);
        }
        ensure!(scores.len() == descriptions.len(), "候选评分与名称数量不一致");
        let winner = self.scores[self.index];
        let payload = DecisionEnvelope {
            turn: i32::from(day) - 1,
            scenario: island_ai::SCENARIO_KEY,
            decision_kind: kind,
            action_index: selected.context("中选动作未进入展示候选")?,
            score: winner.mean_score.unwrap_or(0.0),
            candidate_scores: &scores,
            candidate_descriptions: &descriptions,
            candidate_n: i64::from(winner.samples),
            scenario_extra: extra,
        }
        .to_json();
        let stats = if kind == "train" {
            FrameStats::Actions(self.terminal)
        } else {
            stats
        };
        Ok((FrameOutput { payload, stats }, self.observation))
    }

    // 展示的分数与评级使用同一个整数。搜索分受 Pt 偏好和失败惩罚影响，不能用于评档。
    fn forecast(&self, extra: &mut Value) -> Result<()> {
        if let Some(official) = self.official {
            let score = official.round() as i32;
            let rank = Data::get()?.consts.get_rank_name(pioneer::rank_lookup_score(score)?);
            extra["expected_score"] = json!(score);
            extra["expected_rank"] = json!(rank);
        }
        Ok(())
    }
}

pub(crate) enum Preview<'a> {
    Board {
        game: &'a IslandGame,
        input: &'a PioneerDecision,
        actions: &'a [Action],
        searching: bool,
    },
    Event {
        day: u8,
        title: &'a str,
        after_action: bool,
        preview: bool,
        descriptions: &'a [String],
        effects: &'a [String],
        searching: bool,
    },
}

impl Preview<'_> {
    // 强制单选不创建复评观测，但会话仍需识别同日回退。
    pub(crate) fn forced_position(&self) -> Option<(i32, bool)> {
        match self {
            Self::Board { game, actions: [_], .. } => Some((game.turn(), game.stage() == Stage::Plan.into())),
            _ => None,
        }
    }
}

// 仅供终端显示的附加信息，与小黑板信封的候选按行对齐。
pub(crate) enum FrameStats {
    None,
    Repeat,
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

impl Engine {
    // 运气复评和主搜索共用同一个线程池。
    pub(crate) fn review(
        &self,
        session: &luck::Session,
        observation: Arc<Observation>,
        pioneer: &Value,
        frame: &mut FrameOutput,
    ) -> Result<Option<luck::Session>> {
        let extra = &mut frame.payload["scenario_extra"];
        self.pool.install(|| session.prepare(observation, pioneer, extra))
    }
}

impl From<Value> for FrameOutput {
    fn from(payload: Value) -> Self {
        Self {
            payload,
            stats: FrameStats::None,
        }
    }
}

type PluginResult = (FrameOutput, Option<Arc<Observation>>);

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
            event: None,
        };
        Ok(self.evaluate(&input, config, req.search.seed, None)?.response)
    }

    pub(crate) fn plugin_decision(
        &self,
        value: &Value,
        game_id: u64,
        recent: &mut RecentDecision,
        mut ready: impl FnMut(Preview<'_>) -> Result<()>,
    ) -> Result<PluginResult, Failure> {
        let input = pioneer::decode(value, &self.data).map_err(|e| Failure::invalid(format!("{e:#}")))?;
        let online = Online::new(game_id, recent, &mut ready);
        if let Some(event) = &input.event {
            return self.event_decision(&input.frame, event, online);
        }
        let decision = self.evaluate(&input, self.config.clone(), self.base.sim.seed, Some(online))?;
        Ok(decision.envelope(game_id, &input)?)
    }

    fn verified_board(
        &self,
        req: &PioneerDecision,
        config: &IslandConfig,
        seed: u64,
    ) -> Result<(OnlineRoot, Vec<Action>), Failure> {
        let root = req
            .frame
            .restore(req.planning.as_ref(), &self.base, config, self.data.clone(), seed)?;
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
        let actions = root.game().list_actions().map_err(Failure::conflict)?;
        Ok((root, actions))
    }

    // 排队时已被顶掉的帧只检查是否仍是上次展示的局面，不启动搜索。
    pub(crate) fn repeats_board(&self, recent: &RecentDecision, game_id: u64, value: &Value) -> bool {
        let seed = self.base.sim.seed;
        let Ok(input) = pioneer::decode(value, &self.data) else {
            return false;
        };
        let Ok((root, actions)) = self.verified_board(&input, &self.config, seed) else {
            return false;
        };
        let board = SearchRoot::Board(Box::new(root.game().clone()), actions);
        recent.shown(game_id, &self.config, seed, &board)
    }

    fn evaluate(
        &self,
        req: &PioneerDecision,
        config: IslandConfig,
        seed: u64,
        online: Option<Online<'_>>,
    ) -> Result<Decision, Failure> {
        let start = Instant::now();
        let (root, actions) = self.verified_board(req, &config, seed)?;
        let game = root.game();
        let is_online = online.is_some();
        let choose = || {
            self.pool
                .install(|| Selection::choose(game, &actions, config.clone(), seed, is_online))
                .map_err(Failure::from)
        };
        let pick = if let Some(online) = online {
            let preview = Preview::Board {
                game,
                input: req,
                actions: &actions,
                searching: config.search.search_n > 0 && actions.len() > 1,
            };
            let board = SearchRoot::Board(Box::new(game.clone()), actions.clone());
            online.select(board, &config, seed, preview, choose)?
        } else {
            choose()?
        };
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
    fn envelope(mut self, game_id: u64, input: &PioneerDecision) -> Result<PluginResult> {
        let mut plans = Vec::new();
        let mut descriptions = Vec::new();
        for i in self.pick.visible(input.planning.is_some()) {
            let action = self.actions.get(i).context("候选行动下标越界")?;
            if let Action::Plan(plan) = action {
                plans.push(*plan);
            }
            descriptions.push(action_label(action)?);
        }
        self.response["single_mode_chara_id"] = json!(game_id);
        let (kind, stats) = if let Some(planning) = &input.planning {
            let Some(Action::Plan(winner)) = self.actions.get(self.pick.index) else {
                anyhow::bail!("中选计划下标越界");
            };
            let cost = winner.targets().iter().try_fold(0u32, |sum, target| {
                let edge = planning
                    .legal_upgrades
                    .iter()
                    .find(|e| e.target_state_id == *target)
                    .context("缺少已校验的升级边")?;
                sum.checked_add(edge.cost).context("计划费用溢出")
            })?;
            let remaining = planning.planning_cost.checked_sub(cost).context("计划费用超出预算")?;
            ("plan", FrameStats::Plans { plans, cost, remaining })
        } else {
            ("train", FrameStats::None)
        };
        self.pick
            .publish(input.frame.state.turn, kind, self.response, descriptions, stats)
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

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn frame() -> Result<OnlineFrame> {
        let mut value: Value = serde_json::from_str(include_str!("../../tests/bridge_t1.json"))?;
        let fields = value.as_object_mut().context("缺少请求字段")?;
        fields.remove("cmd");
        fields.remove("id");
        Ok(serde_json::from_value::<Request>(value)?.frame)
    }

    #[test]
    fn plan_reuse_depends_on_search_settings_and_validates_the_current_graph() -> Result<()> {
        let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
        let mut value: Value = serde_json::from_str(include_str!("../../tests/bridge_plan_t24.json"))?;
        let fields = value.as_object_mut().context("缺少规划帧")?;
        fields.remove("cmd");
        fields.remove("id");
        let req: Request = serde_json::from_value(value)?;
        let mut input = PioneerDecision {
            frame: req.frame,
            planning: req.planning,
            observed_panels: None,
            event: None,
        };
        let mut recent = RecentDecision::default();
        let mut config = engine.config.clone();
        config.search.plan_coarse_n = 2;
        config.search.plan_coarse_keep = 4;
        let mut run = |input: &PioneerDecision, cfg: &IslandConfig, seed| {
            let mut ready = |_: Preview<'_>| Ok(());
            let online = Online::new(7, &mut recent, &mut ready);
            engine
                .evaluate(input, cfg.clone(), seed, Some(online))
                .map_err(|err| anyhow::anyhow!(err.message))
        };
        let original = run(&input, &config, 7)?;
        input.planning.as_mut().context("缺少规划")?.legal_upgrades.reverse();
        let repeated = run(&input, &config, 7)?;
        assert!(repeated.pick.reused);
        assert_eq!(original.response["targets"], repeated.response["targets"]);
        assert!(!run(&input, &config, 8)?.pick.reused);
        config.search.plan_coarse_keep = 3;
        assert!(!run(&input, &config, 8)?.pick.reused);
        config.search.search_n = 4;
        assert!(!run(&input, &config, 8)?.pick.reused);
        input.planning.as_mut().context("缺少规划")?.legal_upgrades[0].cost += 1;
        assert!(run(&input, &config, 8).is_err());
        assert_eq!(recent.search_count(), 4);
        Ok(())
    }

    #[test]
    fn board_preview_reports_search_only_for_multiple_actions_with_budget() -> Result<()> {
        let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(2))?;
        for (budget, single, source) in [(0, false, "baseline"), (2, true, "forced_single"), (2, false, "search")] {
            let mut input = PioneerDecision {
                frame: frame()?,
                planning: None,
                observed_panels: Some(Vec::new()),
                event: None,
            };
            input.frame.home_constraints.enabled_commands = if single { vec![301] } else { vec![301, 701] };
            let mut config = engine.config.clone();
            config.search.search_n = budget;
            let mut searching = None;
            let mut ready = |preview: Preview<'_>| {
                assert_eq!(preview.forced_position().is_some(), single);
                if let Preview::Board { searching: active, .. } = preview {
                    searching = Some(active);
                }
                Ok(())
            };
            let mut recent = RecentDecision::default();
            let online = Online::new(7, &mut recent, &mut ready);
            let decision = engine
                .evaluate(&input, config, 7, Some(online))
                .map_err(|e| anyhow::anyhow!(e.message))?;
            assert_eq!(searching, Some(source == "search"));
            let (frame, _) = decision.envelope(7, &input)?;
            let extra = &frame.payload["scenario_extra"];
            assert_eq!(extra["decision_source"], source);
            assert!(extra.get("source").is_none());
        }
        Ok(())
    }
}

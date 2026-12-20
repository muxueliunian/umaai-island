//! 无人岛全程搜索。建设计划先限宽，RACE 以共同随机数比较同一阶段的候选。
//! D-ARC 仅读取本局已揭示的决策和当前候选的模拟终局统计。

mod game;
mod luck;
mod observation;
mod review;

pub use observation::{ObservedSearch, RaceSample, RootSample, SearchTotals};
pub use review::{OnlineSearch, PairedReview, PairedScores};

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rand::rngs::StdRng;
use rand::{RngCore, SeedableRng};
use umaai_core::gamedata::{EventChoice, EventData};
use umasim::game::{Game, Trainer};
use umasim::search::{FlatSearch, RaceFinish, RiskConfig, RolloutOutcome, SearchConfig, SearchOutput, SearchScheme};

use self::luck::History;
use crate::value::EventRoot;
use crate::{Action, IslandConfig, IslandGame, IslandSearchConfig, IslandTrainer, IslandValue, Stage};

umasim::define_terminal_record!(
    /// 一次推演的终局面板。官方评分独立于搜索偏好和失败罚分。
    IslandTerminal,
    /// 每个候选的终局观测统计。
    IslandTerminalStats {
        speed => { key: "speed", label: "速度", unit: "status" },
        stamina => { key: "stamina", label: "耐力", unit: "status" },
        power => { key: "power", label: "力量", unit: "status" },
        guts => { key: "guts", label: "根性", unit: "status" },
        wisdom => { key: "wisdom", label: "智力", unit: "status" },
        pt => { key: "pt", label: "技能 Pt", unit: "pt" },
        career_failed => { key: "career_failed", label: "育成失败", unit: "flag" },
        official_score => { key: "official_score", label: "官方评分", unit: "score" },
    }
);

impl IslandTerminal {
    /// 以同一个分支种子推进规则和决策，返回 RACE 使用的评分与终局。缺少有效终局统计时报错。
    pub fn simulate(
        search: &FlatSearch<IslandGame>,
        game: &IslandGame,
        action: &Action,
        seed: u64,
    ) -> Result<RolloutOutcome<Self>> {
        let outcome = search.simulate_common_extract(game, action, seed, seed, Self::of)?;
        ensure!(
            outcome.terminal.pt.is_finite() && outcome.terminal.official_score.is_finite(),
            "无法提取终局评分"
        );
        Ok(outcome)
    }

    // 引擎的提取回调不可返回 Result，缺表时由采样闭包在归约前拒绝该次推演。
    fn of(game: &IslandGame) -> Self {
        let uma = game.uma();
        let [speed, stamina, power, guts, wisdom] = uma.five_status.map(f64::from);
        Self {
            speed,
            stamina,
            power,
            guts,
            wisdom,
            pt: uma.total_pt().map_or(f64::NAN, f64::from),
            career_failed: f64::from(u8::from(game.career_failed())),
            official_score: uma.calc_score().map_or(f64::NAN, f64::from),
        }
    }
}

/// 以手写基策推演至终局的单局训练员。克隆保留当前历史，后续各自独立推进。
#[derive(Clone)]
pub struct IslandSearchTrainer {
    policy: Arc<Policy>,
    history: History,
}

struct Policy {
    search: FlatSearch<IslandGame>,
    coarse: FlatSearch<IslandGame>,
    recheck: Option<FlatSearch<IslandGame>>,
    scope: IslandSearchConfig,
    hand: IslandTrainer,
    value: IslandValue,
}

struct RiskRequest<'a> {
    history: &'a History,
    config: &'a RiskConfig,
    recheck: &'a FlatSearch<IslandGame>,
    hand: usize,
}

fn independent_search(search: &FlatSearch<IslandGame>, search_n: usize) -> FlatSearch<IslandGame> {
    FlatSearch::new(SearchConfig {
        scheme: SearchScheme::Ucb,
        use_ucb: false,
        search_n,
        ..search.config().clone()
    })
    .with_rollout_trainer(search.rollout_trainer().clone())
    .with_parallel(true)
    .with_strict_rollout(true)
}

impl IslandSearchTrainer {
    /// 校验剧本参数并构造并行 RACE 搜索器。零预算应直接使用 [`IslandTrainer`]。
    pub fn new(config: IslandConfig) -> Result<Self> {
        Self::build(config, |policy| policy)
    }

    fn build(config: IslandConfig, attach: impl FnOnce(Policy) -> Policy) -> Result<Self> {
        config.validate()?;
        let scope = &config.search;
        let engine = SearchConfig {
            scheme: SearchScheme::Race,
            search_n: scope.search_n,
            max_depth: 0,
            radical_factor_max: 0.0,
            pt_favor_rate: scope.pt_favor_rate.unwrap_or(config.trainer.pt_favor_rate),
            ..SearchConfig::default()
        };
        let hand = IslandTrainer::new(config.clone());
        let build = |settings: SearchConfig| -> Result<_> {
            ensure!(settings.search_n > 0, "搜索预算必须为正数");
            ensure!(settings.max_depth == 0, "无人岛搜索要求 max_depth = 0");
            Ok(FlatSearch::<IslandGame>::new(settings)
                .with_rollout_trainer(hand.clone())
                .with_parallel(true)
                .with_strict_rollout(true))
        };
        // 单动作均匀采样不会提前淘汰；复评预算独立于粗筛，关闭 D-ARC 时不创建。
        let search = build(engine.clone())?;
        let recheck = scope
            .darc_enabled
            .then(|| independent_search(&search, scope.search_n.min(256)));
        let policy = Policy {
            coarse: build(engine.clone().with_search_n(scope.plan_coarse_n))?,
            search,
            recheck,
            scope: config.search,
            hand,
            value: IslandValue::new(config.trainer),
        };
        Ok(Self {
            policy: Arc::new(attach(policy)),
            history: History::new()?,
        })
    }

    // 只对建设阶段限宽。纯估值取前 2K，再以每候选 plan_coarse_n 次 RACE 取前 K。
    fn shortlist(
        &self,
        game: &IslandGame,
        actions: &[Action],
        rng: &mut StdRng,
        coarse: impl FnOnce(SearchOutput<usize, IslandTerminalStats>),
    ) -> Result<Vec<usize>> {
        let keep = self.policy.scope.plan_coarse_keep;
        if game.stage() != Stage::Plan.into() || actions.len() <= keep {
            return Ok((0..actions.len()).collect());
        }
        let mut ranked = Vec::with_capacity(actions.len());
        for (index, action) in actions.iter().enumerate() {
            ranked.push((index, self.policy.value.score_action(game, action)?));
        }
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        ranked.truncate(keep.saturating_mul(2));
        let indices: Vec<_> = ranked.iter().map(|&(index, _)| index).collect();
        let mut out = run_race(&self.policy.coarse, game, actions, &indices, rng, None)?.output;
        ensure!(out.action_results.len() == ranked.len(), "粗筛候选与结果不匹配");
        for ((_, score), result) in ranked.iter_mut().zip(&out.action_results) {
            *score = result.mean();
        }
        out.actions = indices;
        coarse(out);
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut selected: Vec<_> = ranked.into_iter().take(keep).map(|(index, _)| index).collect();
        selected.sort_unstable();
        Ok(selected)
    }

    /// 无状态搜索一个多候选决策根，不参与自博弈的风险重排和复评。
    /// actions 为精搜下标到原候选表的映射，统计为实际采样结果。
    pub fn search_root(
        &self,
        game: &IslandGame,
        actions: &[Action],
        rng: &mut StdRng,
    ) -> Result<SearchOutput<usize, IslandTerminalStats>> {
        ensure!(actions.len() > 1, "单候选无需搜索");
        Ok(self.decide_with(game, actions, rng, drop, None)?.output)
    }

    fn hand_choice(&self, game: &IslandGame, actions: &[Action], indices: &[usize], rng: &mut StdRng) -> Result<usize> {
        let subset = indices
            .iter()
            .map(|&i| actions.get(i).cloned().context("精搜候选下标越界"))
            .collect::<Result<Vec<_>>>()?;
        self.policy.hand.select_action(game, &subset, rng)
    }

    /// 用同一 RACE 预算比较实际按钮，以非递归基策从当前选项结算后推演到终局。
    pub fn search_event(&self, root: &EventRoot, rng: &mut StdRng) -> Result<SearchOutput<usize, IslandTerminalStats>> {
        use umasim::search::FlatSearchGame;

        let (game, count) = root.search_inputs()?;
        let search = &self.policy.search;
        let mut output = search.search_indices_with_terminal(game, count, rng, |_, index, seed| {
            let mut game = root.branch(index, seed)?;
            let hand = search.rollout_trainer();
            let mut decision = StdRng::seed_from_u64(seed);
            // 行动前的待选事件已经完成 Begin，但尚未执行当天 Train。
            if game.stage() == Stage::Train.into() {
                game.run_stage(hand, &mut decision)?;
            }
            while game.next() {
                game.run_stage(hand, &mut decision)?;
            }
            game.on_simulation_end(hand, &mut decision)?;
            let terminal = IslandTerminal::of(&game);
            ensure!(
                terminal.pt.is_finite() && terminal.official_score.is_finite(),
                "无法提取事件终局评分"
            );
            Ok(RolloutOutcome {
                score: game.search_score(search.config().pt_favor_rate)?,
                terminal,
            })
        })?;
        // 同样本、同均分时才比较补券机会，保留每个原始按钮的终局统计。
        if let Some(preferred) = root.tie_break()
            && let Some(i) = output.actions.iter().position(|&button| button == preferred)
        {
            let best = &output.action_results[output.best_action_idx];
            let other = &output.action_results[i];
            if best.count() == other.count() && best.mean() == other.mean() {
                output.best_action_idx = i;
            }
        }
        Ok(output)
    }

    fn decide(
        &self,
        game: &IslandGame,
        actions: &[Action],
        rng: &mut StdRng,
    ) -> Result<RaceFinish<IslandTerminalStats>> {
        self.decide_with(game, actions, rng, drop, Some(&self.history))
    }

    fn decide_with(
        &self,
        game: &IslandGame,
        actions: &[Action],
        rng: &mut StdRng,
        coarse: impl FnOnce(SearchOutput<usize, IslandTerminalStats>),
        history: Option<&History>,
    ) -> Result<RaceFinish<IslandTerminalStats>> {
        let indices = self.shortlist(game, actions, rng, coarse)?;
        let policy = &self.policy;
        let risk = if let Some((history, recheck)) = history.zip(policy.recheck.as_ref()) {
            let hand = self.hand_choice(game, actions, &indices, rng)?;
            Some(RiskRequest {
                history,
                config: &policy.scope.risk,
                recheck,
                hand,
            })
        } else {
            None
        };
        let mut finished = run_race(&policy.search, game, actions, &indices, rng, risk)?;
        // 引擎的结果下标属于精搜子集，actions 保留到原动作表的映射。
        finished.output.actions = indices;
        Ok(finished)
    }

    fn choose(
        &self,
        game: &IslandGame,
        actions: &[Action],
        rng: &mut StdRng,
        coarse: impl FnOnce(SearchOutput<usize, IslandTerminalStats>),
        fine: impl FnOnce(SearchOutput<usize, IslandTerminalStats>),
    ) -> Result<usize> {
        if actions.len() == 1 {
            return Ok(0);
        }
        let out = self
            .decide_with(game, actions, rng, coarse, Some(&self.history))?
            .output;
        let index = *out.actions.get(out.best_action_idx).context("搜索结果下标越界")?;
        fine(out);
        Ok(index)
    }
}

fn run_race(
    search: &FlatSearch<IslandGame>,
    game: &IslandGame,
    actions: &[Action],
    indices: &[usize],
    rng: &mut StdRng,
    risk: Option<RiskRequest<'_>>,
) -> Result<RaceFinish<IslandTerminalStats>> {
    let primed = search.sample_race_first(game, indices.len(), rng, move |g, i, seed| {
        let index = *indices.get(i).context("搜索子集下标越界")?;
        let action = actions.get(index).context("根动作下标越界")?;
        IslandTerminal::simulate(search, g, action, seed)
    })?;
    match risk {
        Some(request) => {
            let recheck = |pick| {
                let chosen = *indices.get(pick).context("复评子集下标越界")?;
                reestimate(request.recheck, game, actions, chosen, rng)
            };
            request
                .history
                .finish(game, primed, request.hand, request.config, recheck)
        }
        None => primed.finish(None),
    }
}

// 只从精搜后的决策流副本派生独立样本。按根动作原下标加盐，精搜子集顺序不影响复评。
fn recheck_rng(rng: &StdRng, turn: i32, chosen: usize) -> StdRng {
    let seed = rng.clone().next_u64()
        ^ 0x9E37_79B9_7F4A_7C15
        ^ (turn as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (chosen as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    StdRng::seed_from_u64(seed)
}

fn reestimate(
    search: &FlatSearch<IslandGame>,
    game: &IslandGame,
    actions: &[Action],
    chosen: usize,
    rng: &StdRng,
) -> Result<f64> {
    let action = actions.get(chosen).context("复评根动作下标越界")?;
    official_mean(search, game, action, recheck_rng(rng, game.turn(), chosen))
}

fn official_mean(
    search: &FlatSearch<IslandGame>,
    game: &IslandGame,
    action: &Action,
    mut independent: StdRng,
) -> Result<f64> {
    let out = search.search(game, std::slice::from_ref(action), &mut independent, IslandTerminal::of)?;
    let score = &out.terminal_results.first().context("复评没有终局统计")?.official_score;
    ensure!(
        score.count() as usize == search.config().search_n && score.mean().is_finite(),
        "中选动作复评缺少有效官方评分"
    );
    Ok(score.mean())
}

impl Trainer<IslandGame> for IslandSearchTrainer {
    fn select_action(&self, game: &IslandGame, actions: &[Action], rng: &mut StdRng) -> Result<usize> {
        self.choose(game, actions, rng, drop, drop)
    }

    fn select_choice(&self, game: &IslandGame, choices: &[Vec<EventChoice>], rng: &mut StdRng) -> Result<usize> {
        self.policy.hand.select_choice(game, choices, rng)
    }

    fn select_event_choice(
        &self,
        game: &IslandGame,
        event: &EventData,
        choices: &[Vec<EventChoice>],
        rng: &mut StdRng,
    ) -> Result<usize> {
        self.policy.hand.select_event_choice(game, event, choices, rng)
    }
}

/// 一次最小搜索的结果（示例只暴露决策所需的最小面）
#[derive(Debug, Clone, PartialEq)]
pub struct SearchExample {
    /// 中选动作
    pub best_action: Action,
    /// 中选动作在 `list_actions` 里的下标
    pub best_idx: usize,
    /// 各候选的 rollout 样本数（与候选逐项对齐）
    pub candidate_n: Vec<usize>,
    /// 各候选的算术平均分（与候选逐项对齐）
    pub candidate_means: Vec<f64>,
}

/// 以官方评分对当前决策点做一次 RACE 搜索。种子只初始化搜索决策流。
///
/// 沿用传入的每候选预算，禁止截断。单次搜索没有同局运气历史，关闭 D-ARC。
/// 建设计划使用默认粗筛，未进入精搜的候选样本数和均值记零。
pub fn search_example(game: &IslandGame, config: SearchConfig, seed: u64) -> Result<SearchExample> {
    ensure!(config.max_depth == 0, "无人岛搜索要求 max_depth = 0");
    ensure!(config.scheme == SearchScheme::Race, "无人岛搜索仅支持 Race");
    let mut settings = IslandConfig::default();
    settings.search.search_n = config.search_n;
    settings.search.darc_enabled = false;
    let trainer = IslandSearchTrainer::new(settings)?;
    let actions = game.list_actions()?;
    let out = trainer.decide(game, &actions, &mut StdRng::seed_from_u64(seed))?.output;
    let best_idx = *out.actions.get(out.best_action_idx).context("搜索结果下标越界")?;
    let best_action = actions.get(best_idx).cloned().context("根动作下标越界")?;
    let mut candidate_n = vec![0; actions.len()];
    let mut candidate_means = vec![0.0; actions.len()];
    for (index, result) in out.actions.into_iter().zip(out.action_results) {
        *candidate_n.get_mut(index).context("样本下标越界")? = result.count() as usize;
        *candidate_means.get_mut(index).context("评分下标越界")? = result.mean();
    }
    Ok(SearchExample {
        best_action,
        best_idx,
        candidate_n,
        candidate_means,
    })
}

#[cfg(test)]
mod tests;

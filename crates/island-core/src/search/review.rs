//! 在线复评只接受旧根的精搜下标或基策。两次估计共享选择前的局面和相同的随机场景。

use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow, ensure};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::rng::decision_seed;
use umasim::game::{Game, Trainer};
use umasim::search::{FlatSearch, SearchOutput};

use super::{IslandSearchTrainer, IslandTerminalStats, independent_search, official_mean};
use crate::{Action, BuildPlan, IslandGame, Stage};

/// 在线行动或建设规划的精搜结果和该决策点的配对复评。
pub struct OnlineSearch {
    /// 精搜结果。actions 将精搜下标映射到原候选表。
    pub output: SearchOutput<usize, IslandTerminalStats>,
    /// 基策在完整合法候选表中的下标，可能没有进入规划精搜。
    pub hand_index: usize,
    /// 仅供实选归因的独立样本，不参与本次或后续的排序。
    pub recheck: PairedReview,
}

/// 一次已匹配的实选归因。两侧统计均使用官方终局评分。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairedScores {
    /// 基策在独立场景中的官方均分。
    pub hand_official: f64,
    /// 实选在相同场景中的官方均分。
    pub actual_official: f64,
    /// 每个动作对应的场景数。
    pub samples_per_action: usize,
    /// 实际推演总数。相同动作只统计一次。
    pub total_samples: usize,
    /// 实选和基策是否为同一动作。
    pub same_as_hand: bool,
}

struct Candidate {
    action: Action,
    score: OnceLock<Result<f64>>,
}

impl Candidate {
    fn new(action: Action) -> Self {
        Self { action, score: OnceLock::new() }
    }
}

/// 固定决策时的局面、独立种子和精搜动作顺序。按候选缓存样本，实选归属由调用方确认。
pub struct PairedReview {
    game: Box<IslandGame>,
    hand: Candidate,
    candidates: Vec<Candidate>,
    search: Box<FlatSearch<IslandGame>>,
    seed: u64,
}

impl IslandSearchTrainer {
    /// 在线精搜使用无状态根搜索，配对复评的基策在粗筛前从完整候选集中确定。
    pub fn search_online(&self, game: &IslandGame, actions: &[Action], rng: &mut StdRng) -> Result<OnlineSearch> {
        ensure!(actions.len() > 1, "单候选无需搜索");
        let hand_index = self.policy.hand.select_action(game, actions, &mut rng.clone())?;
        let hand = actions.get(hand_index).context("统计基策下标越界")?.clone();
        let output = self.search_root(game, actions, rng)?;
        let candidates = output
            .actions
            .iter()
            .map(|&i| actions.get(i).cloned().map(Candidate::new).context("精搜下标越界"))
            .collect::<Result<Vec<_>>>()?;
        let samples = self.policy.scope.search_n.min(256) / 2;
        let master = game.rule_master().context("在线复评缺少规则主种子")?;
        let surface = if game.stage() == Stage::Plan.into() { 3 } else { 1 };
        let recheck = PairedReview {
            game: Box::new(game.clone()),
            hand: Candidate::new(hand),
            candidates,
            search: Box::new(independent_search(&self.policy.search, samples)),
            seed: decision_seed(master, game.turn().try_into()?, surface, 0),
        };
        Ok(OnlineSearch { output, hand_index, recheck })
    }
}

impl PairedReview {
    /// 用提交前的设施和预算校验实选计划，返回前半与满额节点均等价的代表。
    pub fn representative_plan(&self, plan: &BuildPlan) -> Result<BuildPlan> {
        self.game.representative_plan(plan)
    }

    /// 用本次局面的已结算赛果核实跨过的比赛。条件目标另需当日已核验的强制节目号。
    pub fn confirms_forced_race(&self, day: u8, program: u32, observed: Option<u32>) -> bool {
        self.game.confirms_forced_race(day, program, observed)
    }

    /// 同局重入时，仅相同局面、候选和复评条件才能复用原样本。
    pub fn same_root(&self, other: &Self) -> bool {
        self.seed == other.seed
            && self.samples_per_action() == other.samples_per_action()
            && self.search.rollout_trainer() == other.search.rollout_trainer()
            && self.hand.action == other.hand.action
            && self
                .candidates
                .iter()
                .map(|c| &c.action)
                .eq(other.candidates.iter().map(|c| &c.action))
            && self.game == other.game
    }

    /// 每个动作的复评样本数。主预算不足两次时为零，不提供运气统计。
    pub fn samples_per_action(&self) -> usize {
        self.search.config().search_n
    }

    fn estimate(&self, candidate: &Candidate) -> Result<f64> {
        ensure!(self.samples_per_action() > 0, "搜索预算不足以配对复评");
        candidate
            .score
            .get_or_init(|| {
                let rng = StdRng::seed_from_u64(self.seed);
                official_mean(&self.search, &self.game, &candidate.action, rng)
            })
            .as_ref()
            .copied()
            .map_err(|e| anyhow!("{e:#}"))
    }

    /// 返回基策官方均分。重复请求使用相同的结果，不追加推演。
    pub fn basis(&self) -> Result<f64> {
        self.estimate(&self.hand)
    }

    /// 按精搜展示下标取配对分数。与基策相同时共用样本，修正实选时仅计算尚未复评的动作。
    pub fn evaluate(&self, displayed_index: usize) -> Result<PairedScores> {
        let action = self.candidates.get(displayed_index).context("实选下标不在精搜候选中")?;
        self.evaluate_action(action)
    }

    /// 实选已确认为基策时复用其独立样本，基策无需进入精搜候选表。
    pub fn evaluate_hand(&self) -> Result<PairedScores> {
        self.evaluate_action(&self.hand)
    }

    fn evaluate_action(&self, candidate: &Candidate) -> Result<PairedScores> {
        let hand_official = self.basis()?;
        let same_as_hand = candidate.action == self.hand.action;
        let actual_official = if same_as_hand {
            hand_official
        } else {
            self.estimate(candidate)?
        };
        let samples_per_action = self.samples_per_action();
        Ok(PairedScores {
            hand_official,
            actual_official,
            samples_per_action,
            total_samples: if same_as_hand {
                samples_per_action
            } else {
                2 * samples_per_action
            },
            same_as_hand,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IslandConfig, IslandTrainer, game::test_game};

    #[test]
    fn unlisted_hand_and_corrected_plan_each_reuse_their_samples() -> Result<()> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(15);
        while game.stage() != Stage::Plan.into() {
            game.run_stage(&IslandTrainer::default(), &mut rng)?;
            assert!(game.next());
        }
        let mut config = IslandConfig::default();
        config.search.search_n = 2;
        config.search.plan_coarse_n = 1;
        config.search.plan_coarse_keep = 1;
        let actions = [
            Action::Plan(BuildPlan::ordered(&[10610, 10110, 10210])?),
            Action::Plan(BuildPlan::ordered(&[10610, 10110, 10310])?),
        ];
        let trainer = IslandSearchTrainer::new(config)?;
        let mut selected = None;
        for seed in 0_u64..100 {
            let result = trainer.search_online(&game, &actions, &mut StdRng::seed_from_u64(seed))?;
            if result.output.actions.len() == 1 && !result.output.actions.contains(&result.hand_index) {
                selected = Some(result);
                break;
            }
        }
        let online = selected.ok_or_else(|| anyhow::anyhow!("未找到粗筛淘汰基策计划的确定性种子"))?;
        assert_eq!(online.output.actions.len(), 1);
        assert!(!online.output.actions.contains(&online.hand_index));
        let review = online.recheck;
        let Action::Plan(hand) = review.hand.action else {
            anyhow::bail!("未选择计划");
        };
        let mut submitted = hand.targets().to_vec();
        submitted.swap(1, 2);
        assert_eq!(review.representative_plan(&BuildPlan::ordered(&submitted)?)?, hand);
        submitted.swap(0, 2);
        assert_ne!(review.representative_plan(&BuildPlan::ordered(&submitted)?)?, hand);
        let basis = review.basis()?;
        let same = review.evaluate_hand()?;
        assert_eq!(same.hand_official, basis);
        assert_eq!(same.actual_official, basis);
        assert_eq!(same.total_samples, 1);
        assert_eq!(same, review.evaluate_hand()?);
        assert!(review.candidates[0].score.get().is_none());
        let corrected = review.evaluate(0)?;
        assert!(review.candidates[0].score.get().is_some());
        assert_eq!(corrected.hand_official, same.hand_official);
        assert!(!corrected.same_as_hand);
        assert_eq!(same, review.evaluate_hand()?);
        assert_eq!(review.evaluate(0)?, corrected);
        assert!(review.evaluate(1).is_err());
        Ok(())
    }
}

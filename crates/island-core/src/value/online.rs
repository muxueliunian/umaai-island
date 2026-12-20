//! 对实局事件逐按钮估值。规则还原和结算留在游戏层，只有可续跑的候选组交给精搜。

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use umaai::Config;

use super::IslandValue;
use crate::game::restore::{Effect, EventInput, EventSource, OnlineFrame, Preview, RestoreError};
use crate::{IslandConfig, IslandData, IslandGame, Stage};

/// 局面错误应报告给宿主，只有事件资料不足时才跳过该次建议。
#[derive(Debug)]
pub enum EventRestoreError {
    /// 局面缺失、不受支持或存在相互矛盾的事实。
    Frame(RestoreError),
    /// 当前按钮、结果或估值依据无法可靠还原。
    Event(anyhow::Error),
}

impl std::fmt::Display for EventRestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Frame(error) => error.fmt(f),
            Self::Event(error) => write!(f, "{error:#}"),
        }
    }
}

impl std::error::Error for EventRestoreError {}

/// 已对齐按钮和结果组的事件根。每次推演只在独立副本上结算当前选项。
pub struct EventRoot {
    game: IslandGame,
    groups: Vec<Vec<Effect>>,
    leaders: Vec<usize>,
    searchable: bool,
    labels: Vec<String>,
    scores: Vec<f64>,
    warnings: Vec<String>,
}

/// 单次事件的只读展示数据，与搜索内部的候选组分开。
pub struct EventPresentation<'a> {
    /// 每个按钮的预览效果，顺序与输入一致。
    pub labels: &'a [String],
    /// 有权重时为基策期望增量，未知概率时为基策下界。
    pub scores: &'a [f64],
    /// 同为基策最优的按钮位置。未知概率时，只有上下界均相同才并列。
    pub leaders: &'a [usize],
    /// 数据来源及限制，包含不能启用搜索的原因。
    pub warnings: &'a [String],
    /// 选项均已识别但无法可靠排序时的原因。
    pub skip_reason: Option<&'a str>,
}

impl EventRoot {
    /// 还原台服待选事件。不执行已发生的 Begin、训练、比赛、外出或其他历史奖励。
    pub fn restore(
        frame: &OnlineFrame,
        event: &EventInput,
        source: EventSource<'_>,
        base: &Config,
        config: &IslandConfig,
        data: Arc<IslandData>,
        seed: u64,
    ) -> Result<Self, EventRestoreError> {
        let stage = if source.after_action { Stage::End } else { Stage::Train };
        let mut root = frame
            .restore_at(stage, None, base, config, data, seed)
            .map_err(EventRestoreError::Frame)?;
        let (groups, searchable) = event
            .groups(&root.game, source, &mut root.warnings)
            .map_err(EventRestoreError::Event)?;
        let value = IslandValue::new(config.trainer);
        let searchable = searchable && !root.settlement_ambiguous;
        Self::evaluate(root.game, groups, &value, searchable, root.warnings).map_err(EventRestoreError::Event)
    }

    fn evaluate(
        game: IslandGame,
        groups: Vec<Vec<Effect>>,
        value: &IslandValue,
        mut searchable: bool,
        mut warnings: Vec<String>,
    ) -> Result<Self> {
        let mut labels = Vec::new();
        let mut scores = Vec::new();
        let mut high = Vec::new();
        let mut uncertain = false;
        for rows in &groups {
            let mut effects = Vec::new();
            let mut low = f64::INFINITY;
            let mut upper = f64::NEG_INFINITY;
            let mut sum = 0.0;
            let mut total = 0.0;
            let mut known = true;
            ensure!(!rows.is_empty(), "按钮缺少有效奖励");
            for row in rows {
                let (preview, label) = row.preview(&game)?;
                let score = match preview {
                    Preview::General(event, points) => {
                        let source = row.preview_game(&game);
                        value.score_event_choice(&source, &event, 0)? + value.event_development(&game, points)?
                    }
                    Preview::Tucker(next) => value.score_state(&next)? - value.score_state(&game)?,
                };
                effects.push(label);
                low = low.min(score);
                upper = upper.max(score);
                if let Some(weight) = row.weight() {
                    total += f64::from(weight);
                    sum += f64::from(weight) * score;
                } else {
                    known = false;
                }
            }
            if rows.len() > 1 && !known {
                ensure!(low.is_finite() && upper.is_finite(), "事件估值区间非有限数");
                uncertain = true;
                scores.push(low);
                high.push(upper);
            } else {
                let score = if rows.len() == 1 { low } else { sum / total };
                ensure!(score.is_finite(), "事件没有有效的结果权重");
                scores.push(score);
                high.push(score);
            }
            labels.push(effects.join(" / "));
        }
        // 先按下界、上界依次比较。并列的顶层区间只需与其余区间比较。
        let best = (0..scores.len())
            .max_by(|&i, &j| {
                scores[i]
                    .total_cmp(&scores[j])
                    .then_with(|| high[i].total_cmp(&high[j]))
            })
            .context("没有可用事件选项")?;
        let tied = |i: usize| scores[i] == scores[best] && high[i] == high[best];
        let ranked = !uncertain || (0..scores.len()).all(|i| tied(i) || high[i] <= scores[best]);
        let leaders = (0..scores.len()).filter(|&i| ranked && tied(i)).collect();
        if uncertain {
            searchable = false;
            if ranked {
                warnings.push("多结果概率未知，按基策区间比较，相同区间并列".into());
            }
        }
        Ok(Self {
            game,
            groups,
            leaders,
            searchable,
            labels,
            scores,
            warnings,
        })
    }

    /// 返回每个按钮的效果与基策依据，不暴露可变候选状态。
    pub fn presentation(&self) -> EventPresentation<'_> {
        EventPresentation {
            labels: &self.labels,
            scores: &self.scores,
            leaders: &self.leaders,
            warnings: &self.warnings,
            skip_reason: self.leaders.is_empty().then_some("多结果概率未知，选项估值区间重叠"),
        }
    }

    /// 选择前的真实局面，不含尚未领取的选项奖励。
    pub fn game(&self) -> &IslandGame {
        &self.game
    }

    /// 基策首选，返回零基显示位置。选项无法可靠排序时为空。
    pub fn best(&self) -> Option<usize> {
        self.leaders.first().copied()
    }

    /// 是否能够推演已知选项直到终局。
    pub fn searchable(&self) -> bool {
        self.searchable
    }

    pub(crate) fn search_inputs(&self) -> Result<(&IslandGame, usize)> {
        ensure!(self.searchable, "事件缺少可续搜的完整分支");
        Ok((&self.game, self.groups.len()))
    }

    pub(crate) fn branch(&self, index: usize, seed: u64) -> Result<IslandGame> {
        let rows = self.groups.get(index).context("事件按钮下标越界")?;
        Effect::branch(&self.game, rows, seed)
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;
    use umasim::game::{FriendOutState, Game};

    use super::*;
    use crate::IslandTrainer;
    use crate::game::test_game;

    fn first_day() -> Result<IslandGame> {
        let mut game = test_game()?;
        game.run_stage(&IslandTrainer::default(), &mut StdRng::seed_from_u64(17))?;
        assert!(game.next());
        Ok(game)
    }

    impl EventRoot {
        /// 用已经推进至选择时点的测试局面建立事件根。
        pub(crate) fn for_test(game: IslandGame, event: &EventInput) -> Result<Self> {
            let mut warnings = Vec::new();
            let source = EventSource {
                story: None,
                after_action: game.stage() == Stage::End.into(),
            };
            let (groups, searchable) = event.groups(&game, source, &mut warnings)?;
            Self::evaluate(game, groups, &IslandValue::default(), searchable, warnings)
        }
    }

    fn points(buttons: &[u32], rows: &[(u32, i32, Option<u32>)]) -> Result<EventRoot> {
        let rewards = rows
            .iter()
            .map(|&(number, pt, weight)| {
                json!({"select_index": number, "prob": weight, "gain_param_array": [
                    {"display_id": 1, "effect_value_0": 30, "effect_value_1": pt, "effect_value_2": 0}
                ]})
            })
            .collect::<Vec<_>>();
        let event: EventInput = serde_json::from_value(json!({
            "event_id": 1, "story_id": 2, "play_timing": 1, "support_card_id": 0,
            "remaining_events": 0, "choice_numbers": buttons, "choice_reward_array": rewards
        }))?;
        EventRoot::for_test(first_day()?, &event)
    }

    #[test]
    fn known_weights_normalize_per_button_and_preserve_exact_ties() -> Result<()> {
        let rows = [
            (1, 100, Some(1)),
            (2, 100, None),
            (1, 200, Some(3)),
            (3, 200, None),
            (4, 200, None),
        ];
        let root = points(&[1, 2, 4, 3], &rows)?;
        let view = root.presentation();
        assert_eq!(view.scores[0], (view.scores[1] + 3.0 * view.scores[2]) / 4.0);
        assert!(view.scores[0] > (view.scores[1] + view.scores[2]) / 2.0);
        assert_eq!(view.leaders, [2, 3]);
        assert_eq!(root.best(), Some(2));
        assert!(root.searchable());
        assert_eq!(root.search_inputs()?.1, 4);
        Ok(())
    }

    #[test]
    fn tucker_scores_are_the_state_differences_of_independent_branches() -> Result<()> {
        let mut game = first_day()?;
        game.friend.out_state = FriendOutState::BeforeUnlock;
        game.uma_mut().vital = 40;
        let event = serde_json::from_value(json!({
            "event_id": 1, "story_id": 809049004, "play_timing": 1, "support_card_id": 30257,
            "remaining_events": 0, "choice_numbers": [2, 1]
        }))?;
        let root = EventRoot::for_test(game.clone(), &event)?;
        assert!(root.searchable());
        let value = IslandValue::default();
        let before = value.score_state(&game)?;
        for (i, &score) in root.presentation().scores.iter().enumerate() {
            let next = root.branch(i, 51)?;
            assert_eq!(next.friend.out_state, FriendOutState::AfterUnlock);
            assert_eq!(next.uma().vital > game.uma().vital, i == 1);
            assert_eq!(next.uma().total_hints > game.uma().total_hints, i == 0);
            assert_eq!(score, value.score_state(&next)? - before);
        }
        assert_eq!(root.game(), &game);
        Ok(())
    }

    #[test]
    fn charm_received_with_bond_does_not_raise_its_estimated_gain() -> Result<()> {
        let mut game = first_day()?;
        game.uma_mut().flags.aijiao = false;
        let slot = game.person_index_of_card(30263).context("缺少测试支援卡")?;
        game.persons_mut()[slot].friendship = 70;
        let bond = json!({
            "display_id": 4, "effect_value_0": game.deck[slot].data.chara_id, "effect_value_1": 5, "effect_value_2": 0
        });
        let charm = json!({"display_id": 9, "effect_value_0": 8, "effect_value_1": 0, "effect_value_2": 0});
        let event = serde_json::from_value(json!({
            "event_id": 1, "story_id": 830263002, "play_timing": 1, "support_card_id": 30263,
            "remaining_events": 0, "choice_numbers": [1, 2, 3], "choice_reward_array": [
                {"select_index": 1, "gain_param_array": [charm, bond]},
                {"select_index": 2, "gain_param_array": [bond]},
                {"select_index": 3, "gain_param_array": [charm]}
            ]
        }))?;
        let root = EventRoot::for_test(game, &event)?;
        let view = root.presentation();
        assert_eq!(view.scores[0], view.scores[1] + view.scores[2]);
        assert!(view.scores[1] > 0.0);
        assert_eq!(view.labels[0], "牵绊+5 爱娇");
        assert_eq!(root.branch(0, 53)?.persons()[slot].friendship, 75);
        Ok(())
    }

    #[test]
    fn friend_preview_is_already_scaled_for_both_estimation_and_rollout() -> Result<()> {
        let mut game = first_day()?;
        let event = serde_json::from_value(json!({
            "event_id": 1, "story_id": 809050001, "play_timing": 1, "support_card_id": 30257,
            "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [
                {"select_index": 1, "gain_param_array": [
                    {"display_id": 1, "effect_value_0": 30, "effect_value_1": 20, "effect_value_2": 0}
                ]},
                {"select_index": 2, "gain_param_array": [
                    {"display_id": 1, "effect_value_0": 10, "effect_value_1": 30, "effect_value_2": 0}
                ]}
            ]
        }))?;
        game.uma_mut().vital = 20;
        assert!(game.friend.event_bonus > 0 && game.friend.vital_bonus > 0);
        game.friend_event_ids.insert(809050001);
        let root = EventRoot::for_test(game.clone(), &event)?;
        game.friend_event_ids.remove(&809050001);
        assert_eq!(root.scores, EventRoot::for_test(game, &event)?.scores);
        let after = root.branch(0, 37)?;
        assert_eq!(after.uma().skill_pt - root.game().uma().skill_pt, 20);
        assert_eq!(root.branch(1, 37)?.uma().vital, 50);
        assert!(after.friend_event_ids.contains(&809050001));
        assert_eq!(after.events.get(&809050001), Some(&1));
        Ok(())
    }

    #[test]
    fn equal_lower_bounds_favor_the_dominant_interval_in_either_order() -> Result<()> {
        let rows = [(1, 100, None), (2, 100, None), (2, 200, None)];
        for (buttons, best) in [([1, 2], 1), ([2, 1], 0)] {
            let root = points(&buttons, &rows)?;
            assert!(!root.searchable());
            assert_eq!(root.best(), Some(best));
            assert_eq!(root.presentation().leaders, [best]);
            assert_eq!(root.scores[0], root.scores[1]);
            assert!(root.presentation().skip_reason.is_none());
        }
        Ok(())
    }

    #[test]
    fn equal_intervals_tie_but_distinct_overlapping_intervals_skip() -> Result<()> {
        let rows = [(1, 100, None), (1, 200, None), (2, 200, None), (2, 100, None)];
        let tied = points(&[2, 1], &rows)?;
        assert_eq!(tied.best(), Some(0));
        assert_eq!(tied.presentation().leaders, [0, 1]);
        assert!(!tied.searchable());

        let mut overlap = rows;
        overlap[3].1 = 150;
        let skipped = points(&[1, 2], &overlap)?;
        assert_eq!(skipped.best(), None);
        assert!(skipped.presentation().leaders.is_empty());
        assert!(skipped.presentation().skip_reason.is_some());
        assert!(skipped.search_inputs().is_err());
        Ok(())
    }
}

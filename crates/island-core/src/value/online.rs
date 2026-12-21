//! 对实局事件逐按钮估值。规则还原和结算留在游戏层，只有可续跑的候选组交给精搜。

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use umaai::Config;

use super::IslandValue;
use crate::game::TicketEffect;
use crate::game::restore::{Effect, EventInput, EventOutcome, EventSource, OnlineFrame, Preview, RestoreError};
use crate::{IslandConfig, IslandData, IslandGame};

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
    event_id: u32,
    buttons: Vec<u32>,
    groups: Vec<Vec<Effect>>,
    leaders: Vec<usize>,
    tie_break: Option<usize>,
    searchable: bool,
    effects: Vec<Vec<EventOutcome>>,
    scores: Vec<f64>,
    warnings: Vec<String>,
}

/// 单次事件的只读展示数据，与搜索内部的候选组分开。
pub struct EventPresentation<'a> {
    /// 每个按钮的互斥结果及其结构化收益，保留按钮与结果顺序。
    pub effects: &'a [Vec<EventOutcome>],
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
        let mut root = frame
            .restore_for_event(source.after_action, base, config, data, seed)
            .map_err(EventRestoreError::Frame)?;
        let (groups, searchable) = event
            .groups(&root.game, source, &mut root.warnings)
            .map_err(EventRestoreError::Event)?;
        let value = IslandValue::new(config.trainer);
        let searchable = searchable && !root.settlement_ambiguous;
        Self::evaluate(root.game, event, groups, &value, searchable, root.warnings).map_err(EventRestoreError::Event)
    }

    fn evaluate(
        game: IslandGame,
        event: &EventInput,
        groups: Vec<Vec<Effect>>,
        value: &IslandValue,
        mut searchable: bool,
        mut warnings: Vec<String>,
    ) -> Result<Self> {
        let mut effects = Vec::new();
        let mut scores = Vec::new();
        let mut high = Vec::new();
        let mut uncertain = false;
        for rows in &groups {
            let mut outcomes = Vec::new();
            let mut low = f64::INFINITY;
            let mut upper = f64::NEG_INFINITY;
            let mut sum = 0.0;
            let mut total = 0.0;
            let mut known = true;
            ensure!(!rows.is_empty(), "按钮缺少有效奖励");
            for row in rows {
                let (preview, outcome) = row.preview(&game)?;
                let score = match preview {
                    Preview::General(event, credits) => {
                        let source = row.preview_game(&game);
                        value.score_event_choice(&source, &event, 0)?
                            + value.event_development(&game, credits.development)?
                            + f64::from(credits.skill_score)
                    }
                    Preview::Tucker(next) => value.score_state(&next)? - value.score_state(&game)?,
                };
                outcomes.push(outcome);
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
            effects.push(outcomes);
        }
        let mut tie_break = None;
        if let Some((take, gain)) = Effect::outing_bonus_pair(&groups, &game)? {
            let ticket = game.outing_ticket(gain)?;
            let skip = 1 - take;
            let delta = value.board(&game)?.outing_development(gain, ticket)?;
            scores[take] = super::finite(scores[skip] + delta)?;
            high[take] = scores[take];
            tie_break = Some(if ticket == TicketEffect::Wasted { skip } else { take });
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
        let mut leaders: Vec<_> = (0..scores.len()).filter(|&i| ranked && tied(i)).collect();
        if leaders.len() > 1
            && let Some(preferred) = tie_break
        {
            leaders.retain(|&i| i == preferred);
        }
        if uncertain {
            searchable = false;
            if ranked {
                warnings.push("多结果概率未知，按基策区间比较，相同区间并列".into());
            }
        }
        Ok(Self {
            game,
            event_id: event.event_id,
            buttons: event.buttons(None).map(|(number, _)| number).collect(),
            groups,
            leaders,
            tie_break,
            searchable,
            effects,
            scores,
            warnings,
        })
    }

    /// 返回每个按钮的效果与基策依据，不暴露可变候选状态。
    pub fn presentation(&self) -> EventPresentation<'_> {
        EventPresentation {
            effects: &self.effects,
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

    /// 两个已核实的塔克追加奖励同分时，返回能保留补券机会的按钮位置。其他事件保留并列。
    pub fn tie_break(&self) -> Option<usize> {
        self.tie_break
    }

    /// 是否能够推演已知选项直到终局。
    pub fn searchable(&self) -> bool {
        self.searchable
    }

    /// 核对事件实例、按钮编号、局面、搜索准入和有序结果组。展示文本与警告不影响搜索。
    /// 行动时点由局面阶段区分，剧情编号随每条结算效果核对。调用方另行核对局号、种子和配置。
    pub fn same_search(&self, other: &Self) -> bool {
        self.event_id == other.event_id
            && self.buttons == other.buttons
            && self.searchable == other.searchable
            && self.groups.len() == other.groups.len()
            && self
                .groups
                .iter()
                .zip(&other.groups)
                .all(|(a, b)| Effect::same_results(a, b))
            && self.game == other.game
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
    use serde_json::{Value, json};
    use umaai::protocol::StoryStatus;
    use umasim::game::{FriendOutState, Game};

    use super::*;
    use crate::game::restore::EventGain;
    use crate::game::test_game;
    use crate::{IslandTrainer, Stage};

    fn first_day() -> Result<IslandGame> {
        at_stage(1, Stage::Train)
    }

    fn at_stage(day: i32, stage: Stage) -> Result<IslandGame> {
        let mut game = test_game()?;
        let mut rng = StdRng::seed_from_u64(17);
        while game.turn() + 1 != day || game.stage() != stage.into() {
            game.run_stage(&IslandTrainer::default(), &mut rng)?;
            assert!(game.next());
        }
        Ok(game)
    }

    impl EventRoot {
        /// 用已经推进至选择时点的测试局面建立事件根。
        pub(crate) fn for_test(game: IslandGame, event: &EventInput) -> Result<Self> {
            Self::with_story(game, event, None)
        }

        fn with_story(game: IslandGame, event: &EventInput, story: Option<&StoryStatus>) -> Result<Self> {
            let mut warnings = Vec::new();
            let source = EventSource {
                story,
                after_action: game.stage() == Stage::End.into(),
            };
            let (groups, searchable) = event.groups(&game, source, &mut warnings)?;
            Self::evaluate(game, event, groups, &IslandValue::default(), searchable, warnings)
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

    fn reward(button: u32, params: &[(u32, i32, i32)]) -> Value {
        let gains: Vec<_> = params
            .iter()
            .map(|&(id, key, amount)| {
                json!({"display_id": id, "effect_value_0": key, "effect_value_1": amount, "effect_value_2": 0})
            })
            .collect();
        json!({"select_index": button, "gain_param_array": gains})
    }

    fn preview_pair(
        game: &IslandGame,
        mut input: Value,
        story: Option<&StoryStatus>,
    ) -> Result<(EventRoot, EventRoot)> {
        let preview = serde_json::from_value(input.clone())?;
        input["choice_reward_array"] = Value::Null;
        let first = serde_json::from_value(input)?;
        Ok((
            EventRoot::with_story(game.clone(), &first, story)?,
            EventRoot::with_story(game.clone(), &preview, story)?,
        ))
    }

    #[test]
    fn tucker_unlock_requires_a_valid_root_and_exact_rewards_to_reuse_search() -> Result<()> {
        let mut game = at_stage(18, Stage::Train)?;
        game.friend.out_state = FriendOutState::BeforeUnlock;
        game.uma_mut().flags.aijiao = true;
        game.uma_mut().vital = game.uma().max_vital;
        let mut input = json!({
            "event_id": 21174, "story_id": 809049004, "play_timing": 1, "support_card_id": 30257,
            "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [
                reward(1, &[(4, 9049, 7), (1, 10, 32), (1, 20, 1), (1, 30, 13), (11, 9049, 0), (9, 26, 0)]),
                reward(2, &[(4, 9049, 7), (1, 20, 1), (1, 1, 6), (1, 2, 6), (1, 4, 6), (6, 200382, 5),
                             (11, 9049, 0), (9, 26, 0)])
            ]
        });
        let (first, preview) = preview_pair(&game, input.clone(), None)?;
        assert!(first.same_search(&preview));
        assert_eq!(first.scores, preview.scores);
        assert_ne!(first.effects, preview.effects);
        assert!(preview.effects[0][0].contains(&EventGain::Vital(32, 0)));
        for index in 0..2 {
            assert_eq!(first.branch(index, 13)?, preview.branch(index, 13)?);
        }
        // 封顶后实收相同也不能抹掉原始奖励差异。
        input["choice_reward_array"][0]["gain_param_array"][1]["effect_value_1"] = json!(31);
        let changed = serde_json::from_value(input.clone())?;
        assert!(!first.same_search(&EventRoot::for_test(game.clone(), &changed)?));
        game.friend.out_state = FriendOutState::AfterUnlock;
        assert!(EventRoot::for_test(game.clone(), &changed).is_err());
        input["choice_reward_array"] = Value::Null;
        assert!(EventRoot::for_test(game, &serde_json::from_value(input)?).is_err());
        Ok(())
    }

    #[test]
    fn outing_bonus_preview_checks_the_progress_and_normalizes_equal_rewards() -> Result<()> {
        let mut game = at_stage(24, Stage::End)?;
        game.friend.out_state = FriendOutState::AfterUnlock;
        game.friend.out_used.fill(false);
        let mut input = json!({
            "event_id": 211075, "story_id": 400011111, "play_timing": 6, "support_card_id": 0,
            "remaining_events": 0, "last_command_id": 390, "choice_numbers": [1, 2], "choice_reward_array": [
                reward(1, &[(45, 80, 0), (1, 30, 3)]),
                reward(2, &[(1, 30, 3)])
            ]
        });
        assert!(EventRoot::for_test(game.clone(), &serde_json::from_value(input.clone())?).is_err());
        game.friend.out_used[0] = true;
        let (first, preview) = preview_pair(&game, input.clone(), None)?;
        assert!(first.same_search(&preview));
        // T24 本日行动已结束，本期无法再用券，放弃发展 Pt 无法保留补券机会。
        assert_eq!(first.tie_break(), Some(0));
        assert_eq!(preview.tie_break(), first.tie_break());
        for index in 0..2 {
            assert_eq!(first.branch(index, 17)?, preview.branch(index, 17)?);
        }
        input["choice_reward_array"][0]["gain_param_array"][0]["effect_value_0"] = json!(30);
        let changed = serde_json::from_value(input.clone())?;
        let adjusted = EventRoot::for_test(game.clone(), &changed)?;
        assert!(!first.same_search(&adjusted));
        assert_eq!(adjusted.tie_break(), Some(0));
        assert_eq!(Effect::outing_bonus_pair(&adjusted.groups, &game)?, Some((0, 30)));
        let received = adjusted.branch(0, 17)?.eval_state();
        assert_eq!(received.points, game.eval_state().points + 30);
        input["choice_numbers"] = json!([2, 1]);
        let reversed = EventRoot::for_test(game.clone(), &serde_json::from_value(input.clone())?)?;
        assert_eq!(reversed.tie_break(), Some(1));
        assert_eq!(reversed.scores, [adjusted.scores[1], adjusted.scores[0]]);
        for other in [
            reward(2, &[(1, 30, 4)]),
            reward(2, &[(1, 30, 3), (1, 1, 1)]),
            reward(2, &[(1, 30, 3), (45, 30, 0)]),
        ] {
            input["choice_reward_array"][1] = other;
            let conflict = EventRoot::for_test(game.clone(), &serde_json::from_value(input.clone())?)?;
            assert_eq!(conflict.tie_break(), None);
        }
        input["last_command_id"] = json!(701);
        assert!(EventRoot::for_test(game, &serde_json::from_value(input)?).is_err());
        Ok(())
    }

    #[test]
    fn tucker_preview_matches_ura_only_without_an_extra_friend_multiplier() -> Result<()> {
        let mut game = at_stage(28, Stage::Train)?;
        game.uma_mut().flags.aijiao = false;
        let story = serde_json::from_value(json!({
            "Id": 809049031, "Choices": [
                [{"SuccessEffectValue": {"Values": [0, 13, 0, 13, 0, 0, 0, 0, 5, 0]}}],
                [{"SuccessEffectValue": {"Values": [0, 0, 6, 0, 0, 0, 0, 16, 5, 0]}}]
            ]
        }))?;
        let input = json!({
            "event_id": 20000, "story_id": 809049031, "play_timing": 1, "support_card_id": 30257,
            "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [
                reward(1, &[(4, 9049, 5), (1, 2, 13), (1, 4, 13)]),
                reward(2, &[(4, 9049, 5), (1, 10, 16), (1, 3, 6)])
            ]
        });
        let (first, preview) = preview_pair(&game, input.clone(), Some(&story))?;
        assert_ne!(first.presentation().warnings, preview.presentation().warnings);
        assert!(first.same_search(&preview));
        for index in 0..2 {
            assert_eq!(first.branch(index, 11)?, preview.branch(index, 11)?);
        }
        game.friend_event_ids.insert(809049031);
        let (scaled, observed) = preview_pair(&game, input, Some(&story))?;
        assert!(!scaled.same_search(&observed));
        assert_ne!(
            scaled.branch(0, 11)?.uma().five_status,
            observed.branch(0, 11)?.uma().five_status
        );
        Ok(())
    }

    #[test]
    fn extra_training_preview_collapses_ineffective_treatment_for_island_training() -> Result<()> {
        let mut game = at_stage(28, Stage::End)?;
        game.uma_mut().flags = umaai_core::UmaFlags {
            lucky_count: 1,
            ..Default::default()
        };
        let input = json!({
            "event_id": 7017, "story_id": 501011715, "play_timing": 6, "support_card_id": 0,
            "remaining_events": 0, "choice_numbers": [1, 2], "last_command_id": 3101, "choice_reward_array": [
                reward(1, &[(2, 10, 5), (4, 9002, 5), (14, 1, 5)]),
                reward(1, &[(2, 10, 5), (4, 9002, 5), (14, 1, 5), (16, 1, 0)]),
                reward(2, &[(1, 10, 5)])
            ]
        });
        let (first, preview) = preview_pair(&game, input, None)?;
        assert!(first.searchable() && first.same_search(&preview));
        for index in 0..2 {
            assert_eq!(first.branch(index, 51)?, preview.branch(index, 51)?);
        }
        Ok(())
    }

    #[test]
    fn preview_restoring_missing_speed_requires_a_new_search() -> Result<()> {
        let story = serde_json::from_value(json!({
            "Id": 501011510, "Choices": [
                [{"SuccessEffectValue": {"Values": [0, 5, 0, 0, 0, 0, 0, 0, 0, 0]}}],
                [{"SuccessEffectValue": {"Values": [0, 0, 0, 0, 5, 0, 0, 5, 0, 0]}}]
            ]
        }))?;
        let input = json!({
            "event_id": 10000, "story_id": 501011510, "play_timing": 1, "support_card_id": 0,
            "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [
                reward(1, &[(1, 1, 5), (1, 2, 5)]), reward(2, &[(1, 10, 5), (1, 5, 5)])
            ]
        });
        let (first, preview) = preview_pair(&at_stage(4, Stage::Train)?, input, Some(&story))?;
        assert!(!first.same_search(&preview));
        assert_eq!(
            preview.branch(0, 7)?.uma().five_status[0],
            first.branch(0, 7)?.uma().five_status[0] + 5
        );
        Ok(())
    }

    #[test]
    fn search_equivalence_checks_root_order_and_only_weights_used_in_sampling() -> Result<()> {
        let rows = [(1, 10, Some(1)), (1, 30, Some(1)), (2, 15, None)];
        let first = points(&[1, 2], &rows)?;
        let mut single = rows;
        single[2].2 = Some(100);
        let mut other = points(&[1, 2], &single)?;
        assert!(first.same_search(&other));
        other.searchable = false;
        assert!(!first.same_search(&other));
        other.searchable = true;
        other.game.uma_mut().skill_pt += 1;
        assert!(!first.same_search(&other));
        assert!(!first.same_search(&points(&[2, 1], &rows)?));
        let mut alternatives = rows;
        alternatives.swap(0, 1);
        assert!(!first.same_search(&points(&[1, 2], &alternatives)?));
        alternatives = rows;
        alternatives[0].2 = Some(3);
        assert!(!first.same_search(&points(&[1, 2], &alternatives)?));
        Ok(())
    }

    #[test]
    fn skill_labels_can_change_without_changing_the_hint_ledger() -> Result<()> {
        let game = first_day()?;
        let root = |id| {
            let event = serde_json::from_value(json!({
                "event_id": 1, "story_id": 2, "play_timing": 1, "support_card_id": 0,
                "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [
                    reward(1, &[(6, id, 2)]), reward(2, &[(1, 30, 5)])
                ]
            }))?;
            EventRoot::for_test(game.clone(), &event)
        };
        let (a, b) = (root(200011)?, root(200012)?);
        assert_ne!(a.effects, b.effects);
        assert!(a.same_search(&b));
        assert_eq!(a.branch(0, 27)?, b.branch(0, 27)?);
        assert!(!a.same_search(&root(200382)?));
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
        assert!(matches!(
            &view.effects[0][0][..],
            [EventGain::Friendship(5, 5), EventGain::Added(flags)] if flags.aijiao
        ));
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

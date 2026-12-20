//! 小黑板的待选事件。严格保留按钮顺序，基策与精搜都按按钮下标返回建议。

mod labels;

use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use island_ai::SCENARIO_KEY;
use island_ai::pioneer::{EventIssue, PioneerEvent};
use island_core::game::restore::{EventSource, OnlineFrame};
use island_core::value::{EventRestoreError, EventRoot};
use island_core::{IslandConfig, IslandSearchTrainer};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::{Value, json};
use umaai::protocol::skipped_payload;

use super::{Engine, Failure, FrameOutput, FrameStats, Online, PluginResult, Preview, SearchRoot, Selection};

fn single_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "")
}

fn buttons<'a>(choices: impl Iterator<Item = (u32, Option<&'a str>)>) -> (Vec<u32>, Vec<String>) {
    choices
        .enumerate()
        .map(|(i, (number, text))| {
            let mut label = format!("选项 {}", i + 1);
            if u32::try_from(i + 1).ok() != Some(number) {
                label.push_str(&format!("（编号 {number}）"));
            }
            if let Some(text) = text.map(single_line).filter(|s| !s.is_empty()) {
                label.push_str("  ");
                label.push_str(&text);
            }
            (number, label)
        })
        .unzip()
}

struct EventDecision {
    day: u8,
    event_id: Option<u32>,
    story_id: Option<u32>,
    title: String,
    after_action: bool,
    has_preview: bool,
    numbers: Vec<u32>,
    descriptions: Vec<String>,
}

impl EventDecision {
    fn new(day: u8, event: Result<&PioneerEvent, &EventIssue>) -> Self {
        match event {
            Ok(event) => {
                let input = &event.input;
                let (numbers, descriptions) = buttons(input.buttons(event.story.as_ref()));
                Self {
                    day,
                    event_id: Some(input.event_id),
                    story_id: Some(input.story_id),
                    title: event
                        .story
                        .as_ref()
                        .map(|s| single_line(&s.name))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("剧情 {}", input.story_id)),
                    after_action: event.after_action,
                    has_preview: input.has_preview(),
                    numbers,
                    descriptions,
                }
            }
            Err(issue) => {
                let (numbers, descriptions) = buttons(issue.choice_numbers.iter().map(|&n| (n, None)));
                Self {
                    day,
                    event_id: issue.event_id,
                    story_id: issue.story_id,
                    title: single_line(issue.title.as_deref().unwrap_or("待选事件")),
                    after_action: issue.after_action,
                    has_preview: issue.has_preview,
                    numbers,
                    descriptions,
                }
            }
        }
    }

    fn fill(&self, result: &mut Value, game_id: u64, effects: &[String]) {
        result["single_mode_chara_id"] = json!(game_id);
        result["event_id"] = json!(self.event_id);
        result["story_title"] = json!(self.title);
        result["after_action"] = json!(self.after_action);
        result["has_preview"] = json!(self.has_preview);
        result["choice_numbers"] = json!(self.numbers);
        result["effects"] = json!(effects);
    }

    fn chosen(&self, index: usize) -> Result<u32> {
        self.numbers.get(index).copied().context("事件中选下标越界")
    }

    fn skip(&self, game_id: u64, reason: &str, effects: &[String]) -> PluginResult {
        let story = self.story_id.and_then(|id| i32::try_from(id).ok());
        let mut result = skipped_payload(i32::from(self.day) - 1, SCENARIO_KEY, story, reason);
        self.fill(&mut result, game_id, effects);
        result["decision_kind"] = json!("event");
        result["candidate_descriptions"] = json!(self.descriptions);
        (FrameOutput::from(result), None)
    }

    fn recommend(
        self,
        root: Arc<EventRoot>,
        online: Online<'_>,
        config: &IslandConfig,
        seed: u64,
        start: Instant,
        search: impl FnOnce(&EventRoot) -> Result<Selection>,
    ) -> Result<PluginResult, Failure> {
        let game_id = online.game_id;
        let view = root.presentation();
        let effects = labels::render(view.effects)?;
        if let Some(reason) = view.skip_reason {
            return Ok(self.skip(game_id, reason, &effects));
        }
        let searching = config.search.search_n > 0 && root.searchable();
        let preview = Preview::Event {
            day: self.day,
            title: &self.title,
            after_action: self.after_action,
            preview: self.has_preview,
            descriptions: &self.descriptions,
            effects: &effects,
            searching,
        };
        let count = view.scores.len();
        let baseline = || Selection::direct(root.best().context("缺少有效基策")?, count, "baseline");
        let mut warnings = view.warnings.to_vec();
        let candidates = SearchRoot::Event(root.clone());
        let pick = online.select(candidates, config, seed, preview, || {
            if !searching {
                return Ok(baseline()?);
            }
            match search(&root) {
                Ok(pick) => Ok(pick),
                Err(error) => {
                    warnings.push(format!("事件搜索未完成，改用基策（{error:#}）"));
                    Ok(baseline()?)
                }
            }
        })?;
        let leaders = if root.tie_break().is_some() {
            vec![pick.index]
        } else {
            pick.event_leaders(view.leaders)?
        };
        let mut extra = json!({
            "decision_source": pick.source,
            "story_id": self.story_id,
            "best_indices": leaders,
            "baseline_scores": view.scores,
            "diagnostics": {
                "warnings": warnings,
                "elapsed_ms": start.elapsed().as_millis(),
            }
        });
        self.fill(&mut extra, game_id, &effects);
        extra["choice_number"] = json!(self.chosen(pick.index)?);
        Ok(pick.publish(self.day, "event", extra, self.descriptions, FrameStats::None)?)
    }
}

impl Engine {
    pub(super) fn event_decision(
        &self,
        frame: &OnlineFrame,
        event: Result<&PioneerEvent, &EventIssue>,
        online: Online<'_>,
    ) -> Result<PluginResult, Failure> {
        let game_id = online.game_id;
        let start = Instant::now();
        let day = frame.state.turn;
        let info = EventDecision::new(day, event);
        let event = match event {
            Ok(event) => event,
            Err(issue) => {
                // 事件资料缺失不能遮住坏局面。
                frame.restore_for_event(
                    issue.after_action,
                    &self.base,
                    &self.config,
                    self.data.clone(),
                    self.base.sim.seed,
                )?;
                return Ok(info.skip(game_id, &issue.reason, &[]));
            }
        };
        let input = &event.input;
        let source = EventSource {
            story: event.story.as_ref(),
            after_action: event.after_action,
        };
        let root = match EventRoot::restore(
            frame,
            input,
            source,
            &self.base,
            &self.config,
            self.data.clone(),
            self.base.sim.seed,
        ) {
            Ok(root) => Arc::new(root),
            Err(EventRestoreError::Frame(error)) => return Err(error.into()),
            Err(EventRestoreError::Event(error)) => return Ok(info.skip(game_id, &format!("{error:#}"), &[])),
        };
        let seed = self.base.sim.seed;
        let search = |root: &EventRoot| {
            let mut decision = StdRng::seed_from_u64(seed);
            let trainer = IslandSearchTrainer::new(self.config.clone())?;
            let output = self.pool.install(|| trainer.search_event(root, &mut decision))?;
            Selection::searched(output, root.presentation().scores.len(), false)
        };
        info.recommend(root, online, &self.config, seed, start, search)
    }
}

#[cfg(test)]
mod tests {
    use island_core::testing;
    use serde_json::Value;

    use super::*;
    use crate::bridge::RecentDecision;
    use crate::bridge::decide::tests::frame;

    fn decide_event(engine: &Engine, frame: &OnlineFrame, event: &PioneerEvent) -> Result<PluginResult, Failure> {
        let mut recent = RecentDecision::default();
        engine.event_decision(frame, Ok(event), Online::new(7, &mut recent, &mut |_| Ok(())))
    }

    fn event(preview: Value) -> Result<PioneerEvent> {
        Ok(PioneerEvent {
            input: serde_json::from_value(json!({
                "event_id": 1, "story_id": 2, "play_timing": 1, "support_card_id": 0,
                "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": preview
            }))?,
            story: None,
            after_action: false,
        })
    }

    fn points(button: u32, pt: i32) -> Value {
        json!({"select_index": button, "gain_param_array": [
            {"display_id": 1, "effect_value_0": 30, "effect_value_1": pt, "effect_value_2": 0}
        ]})
    }

    fn outing_frame(points: u32, tickets: u8) -> Result<OnlineFrame> {
        let mut frame = frame()?;
        frame.state.turn = if points >= 400 { 11 } else { 8 };
        frame.state.pj_total = 6;
        frame.home_constraints.enabled_commands.clear();
        frame.home_constraints.disabled_commands.clear();
        let tucker = frame.tucker.as_mut().context("缺少塔克")?;
        tucker.stage = 2;
        tucker.outgoing_used = 1;
        let state = &mut frame.construction;
        state.active_plan = serde_json::from_value(json!([
            {"priority":1, "facility_id":106, "prev_state_id":10600, "target_state_id":10610},
            {"priority":2, "facility_id":101, "prev_state_id":10100, "target_state_id":10110},
            {"priority":3, "facility_id":102, "prev_state_id":10200, "target_state_id":10210}
        ]))?;
        state.facilities[5] = 10610;
        if points >= 400 {
            state.facilities[..2].copy_from_slice(&[10110, 10210]);
        }
        state.settled = None;
        state.pioneer_pt = points;
        state.tickets = Some(tickets);
        Ok(frame)
    }

    fn outing_event(preview: bool) -> Result<PioneerEvent> {
        let mut take = points(1, 3);
        let gains = take["gain_param_array"].as_array_mut().context("缺少奖励列表")?;
        gains.push(json!({
            "display_id": 45, "effect_value_0": 80, "effect_value_1": 0, "effect_value_2": 0
        }));
        let rewards = preview.then(|| json!([take, points(2, 3)]));
        Ok(PioneerEvent {
            input: serde_json::from_value(json!({
                "event_id": 211075, "story_id": 400011111, "play_timing": 6, "support_card_id": 0,
                "last_command_id": 390, "remaining_events": 0, "choice_numbers": [2, 1], "choice_reward_array": rewards
            }))?,
            story: None,
            after_action: true,
        })
    }

    #[test]
    fn outing_baseline_distinguishes_early_tickets_from_wasted_refreshes() -> Result<()> {
        let engine = Engine::online(&testing::data_dir(), None, Some(0))?;
        for (progress, tickets, choice) in [(320, 0, 1), (320, 1, 2), (319, 1, 1), (648, 1, 1)] {
            let frame = outing_frame(progress, tickets)?;
            for preview in [false, true] {
                let (output, _) =
                    decide_event(&engine, &frame, &outing_event(preview)?).map_err(|e| anyhow::anyhow!(e.message))?;
                let extra = &output.payload["scenario_extra"];
                assert_eq!(extra["choice_number"], choice, "{progress} Pt / {tickets} 券");
                assert_eq!(extra["best_indices"], json!([2 - choice]));
            }
        }
        Ok(())
    }

    #[test]
    fn outing_with_identical_rollouts_picks_the_bonus_even_when_buttons_are_reversed() -> Result<()> {
        let engine = Engine::online(&testing::data_dir(), Some(7), Some(4))?;
        let frame = outing_frame(648, 1)?;
        let mut recent = RecentDecision::default();
        for preview in [false, true] {
            let event = outing_event(preview)?;
            let (output, _) = engine
                .event_decision(&frame, Ok(&event), Online::new(7, &mut recent, &mut |_| Ok(())))
                .map_err(|e| anyhow::anyhow!(e.message))?;
            let row = output.payload;
            let extra = &row["scenario_extra"];
            assert_eq!(extra["decision_source"], "search");
            assert_eq!(row["candidate_scores"][0], row["candidate_scores"][1]);
            assert_eq!(row["action_index"], 1);
            assert_eq!(extra["choice_number"], 1);
            assert_eq!(extra["best_indices"], json!([1]));
            assert_eq!(extra["diagnostics"]["search_reused"] == true, preview);
        }
        assert_eq!(recent.search_count(), 1);
        Ok(())
    }

    #[test]
    fn unchanged_facilities_require_explicit_settlement_for_event_search() -> Result<()> {
        let engine = Engine::online(&testing::data_dir(), None, Some(2))?;
        let mut frame = frame()?;
        frame.deck.cards[5] = 302572;
        frame.deck.card_levels[5] = 40;
        frame.state.turn = 4;
        frame.state.pj_total = 6;
        frame.home_constraints.enabled_commands.clear();
        frame.home_constraints.disabled_commands.clear();
        frame.construction.planning_cost = 300;
        frame.construction.gain_shima_training_pt_array = vec![100, 300];
        frame.construction.pioneer_pt = 120;
        frame.construction.active_plan = serde_json::from_value(json!([
            {"priority":1, "facility_id":106, "prev_state_id":10600, "target_state_id":10610},
            {"priority":2, "facility_id":101, "prev_state_id":10100, "target_state_id":10110}
        ]))?;
        let event = serde_json::from_value(json!({
            "event_id": 1, "story_id": 2, "play_timing": 6, "support_card_id": 0,
            "remaining_events": 0, "choice_numbers": [1, 2], "choice_reward_array": [points(1, 10), points(2, 20)]
        }))?;
        for settled in [None, Some(0), Some(100)] {
            frame.construction.settled = settled;
            let source = EventSource {
                story: None,
                after_action: true,
            };
            let root = EventRoot::restore(
                &frame,
                &event,
                source,
                &engine.base,
                &engine.config,
                engine.data.clone(),
                7,
            )?;
            assert_eq!(root.best(), Some(1));
            assert_eq!(root.searchable(), settled.is_some());
            let warnings = root.presentation().warnings;
            assert_eq!(
                warnings.iter().any(|s| s.contains("无法确认建设节点")),
                settled.is_none()
            );
        }
        Ok(())
    }

    #[test]
    fn bad_frames_propagate_even_when_the_event_has_no_effect_data() -> Result<()> {
        let engine = Engine::online(&testing::data_dir(), None, Some(0))?;
        let frame = frame()?;
        let event = event(Value::Null)?;
        let decide = |frame: &OnlineFrame| decide_event(&engine, frame, &event);
        let (skip, _) = decide(&frame).map_err(|e| anyhow::anyhow!(e.message))?;
        assert_eq!(skip.payload["type"], "info");
        assert_eq!(skip.payload["event"], "frame_skipped");
        assert_eq!(skip.payload["after_action"], false);
        assert_eq!(skip.payload["has_preview"], false);

        let mut incomplete = frame.clone();
        incomplete.tucker = None;
        let mut unsupported = frame.clone();
        unsupported.deck.card_levels[4] = 31;
        let mut conflict = frame;
        conflict.state.vital = -1;
        for (frame, kind) in [
            (incomplete, "incomplete_state"),
            (unsupported, "unsupported_deck"),
            (conflict, "constraint_conflict"),
        ] {
            let error = decide(&frame).err().context("坏帧被错误地跳过")?;
            assert_eq!(json!(error)["kind"], kind);
        }
        Ok(())
    }

    #[test]
    fn overlapping_preview_keeps_after_action_timing_in_the_skipped_frame() -> Result<()> {
        let engine = Engine::online(&testing::data_dir(), None, Some(0))?;
        let mut frame = frame()?;
        frame.home_constraints.enabled_commands.clear();
        frame.home_constraints.disabled_commands.clear();
        let mut event = event(json!([points(1, 100), points(1, 200), points(2, 150)]))?;
        event.after_action = true;
        let (skip, _) = decide_event(&engine, &frame, &event).map_err(|e| anyhow::anyhow!(e.message))?;
        assert_eq!(skip.payload["event"], "frame_skipped");
        assert_eq!(skip.payload["after_action"], true);
        assert_eq!(skip.payload["has_preview"], true);
        assert_eq!(skip.payload["effects"].as_array().context("缺少预览")?.len(), 2);
        Ok(())
    }

    #[test]
    fn race_ties_require_the_winners_sample_count() -> Result<()> {
        let mut pick = Selection::direct(2, 4, "search")?;
        let scores = [(112.0, 1), (112.0, 8), (112.0, 8), (111.0, 8)];
        for (row, (score, n)) in pick.scores.iter_mut().zip(scores) {
            row.mean_score = Some(score);
            row.samples = n;
        }
        assert_eq!(pick.event_leaders(&[0])?, [1, 2]);
        Ok(())
    }

    #[test]
    fn baseline_publishes_only_dominant_buttons_even_with_equal_display_scores() -> Result<()> {
        let engine = Engine::online(&testing::data_dir(), None, Some(0))?;
        let event = event(json!([points(1, 100), points(2, 100), points(2, 200)]))?;
        let (decision, _) = decide_event(&engine, &frame()?, &event).map_err(|e| anyhow::anyhow!(e.message))?;
        let extra = &decision.payload["scenario_extra"];
        assert_eq!(extra["decision_source"], "baseline");
        assert!(extra.get("source").is_none());
        assert_eq!(extra["choice_number"], 2);
        assert_eq!(extra["best_indices"], json!([1]));
        assert_eq!(extra["baseline_scores"][0], extra["baseline_scores"][1]);
        Ok(())
    }
}

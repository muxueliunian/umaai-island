//! 小黑板的待选事件。严格保留按钮顺序，基策与精搜都按按钮下标返回建议。

use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use island_ai::SCENARIO_KEY;
use island_ai::pioneer::PioneerEvent;
use island_core::IslandSearchTrainer;
use island_core::game::restore::{EventSource, OnlineFrame};
use island_core::value::{EventRestoreError, EventRoot};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::json;
use umaai::protocol::skipped_payload;

use super::{Engine, Failure, FrameOutput, FrameStats, Online, PluginResult, Preview, SearchRoot, Selection};

fn single_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "")
}

impl Engine {
    fn choose_event(&self, root: &EventRoot, count: usize) -> Result<Selection> {
        let mut decision = StdRng::seed_from_u64(self.base.sim.seed);
        let trainer = IslandSearchTrainer::new(self.config.clone())?;
        let output = self.pool.install(|| trainer.search_event(root, &mut decision))?;
        Selection::searched(output, count, false)
    }

    pub(super) fn event_decision(
        &self,
        frame: &OnlineFrame,
        event: &PioneerEvent,
        online: Online<'_>,
    ) -> Result<PluginResult, Failure> {
        let game_id = online.game_id;
        let start = Instant::now();
        let day = frame.state.turn;
        let input = &event.input;
        let title = event
            .story
            .as_ref()
            .map(|s| single_line(&s.name))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("剧情 {}", input.story_id));
        let source = EventSource {
            story: event.story.as_ref(),
            after_action: event.after_action,
        };
        let (buttons, descriptions): (Vec<_>, Vec<_>) = input
            .buttons(source.story)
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
            .unzip();
        let skip = |reason: &str, effects: &[String]| {
            let story = i32::try_from(input.story_id).ok();
            let mut result = skipped_payload(i32::from(day) - 1, SCENARIO_KEY, story, reason);
            result["decision_kind"] = json!("event");
            result["single_mode_chara_id"] = json!(game_id);
            result["event_id"] = json!(input.event_id);
            result["story_title"] = json!(title);
            result["after_action"] = json!(event.after_action);
            result["has_preview"] = json!(input.has_preview());
            result["choice_numbers"] = json!(buttons);
            result["candidate_descriptions"] = json!(descriptions);
            result["effects"] = json!(effects);
            (FrameOutput::from(result), None)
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
            Err(EventRestoreError::Event(error)) => return Ok(skip(&format!("{error:#}"), &[])),
        };
        let view = root.presentation();
        if let Some(reason) = view.skip_reason {
            return Ok(skip(reason, view.labels));
        }
        let searching = self.config.search.search_n > 0 && root.searchable();
        let preview = Preview::Event {
            day,
            title: &title,
            after_action: event.after_action,
            preview: input.has_preview(),
            descriptions: &descriptions,
            effects: view.labels,
            searching,
        };
        let baseline = || Selection::direct(root.best().context("缺少有效基策")?, buttons.len(), "baseline");
        let mut warnings = view.warnings.to_vec();
        let candidates = SearchRoot::Event(root.clone());
        let pick = online.select(candidates, &self.config, self.base.sim.seed, preview, || {
            if !searching {
                return Ok(baseline()?);
            }
            match self.choose_event(&root, buttons.len()) {
                Ok(pick) => Ok(pick),
                Err(error) => {
                    warnings.push(format!("事件搜索未完成，改用基策（{error:#}）"));
                    Ok(baseline()?)
                }
            }
        })?;
        let selected = buttons.get(pick.index).context("事件中选下标越界")?;
        let extra = json!({
            "single_mode_chara_id": game_id,
            "decision_source": pick.source,
            "story_id": input.story_id,
            "story_title": title,
            "event_id": input.event_id,
            "after_action": event.after_action,
            "has_preview": input.has_preview(),
            "choice_number": selected,
            "choice_numbers": buttons,
            "best_indices": pick.event_leaders(view.leaders)?,
            "effects": view.labels,
            "baseline_scores": view.scores,
            "diagnostics": {
                "warnings": warnings,
                "elapsed_ms": start.elapsed().as_millis(),
            }
        });
        Ok(pick.publish(day, "event", extra, descriptions, FrameStats::None)?)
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
        engine.event_decision(frame, event, Online::new(7, &mut recent, &mut |_| Ok(())))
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

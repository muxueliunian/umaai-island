//! 终端在搜索前展示核验后的面板，搜索完成且局面仍有效时才显示建议。

use std::collections::BTreeSet;
use std::io::Write;

use anyhow::{Context, Result, ensure};
use island_ai::SCENARIO_KEY;
use serde_json::Value;
use umaai::protocol::connected_payload;
use umaai_cli::render::term;

use super::board;
use crate::bridge::{FrameOutput, FrameStats, Preview};

// 标题、按钮原文和技能名称可能单独更新，不影响对应的推演。
#[derive(PartialEq)]
struct EventText {
    title: String,
    preview: bool,
    choices: Vec<String>,
}

pub(super) struct Display<'a> {
    out: &'a mut dyn Write,
    json: bool,
    color: bool,
    computing: bool,
    width: usize,
    game: Option<u64>,
    event: Option<EventText>,
    warnings: BTreeSet<String>,
}

impl<'a> Display<'a> {
    pub(super) fn start(out: &'a mut dyn Write, json: bool, live: bool) -> Result<Self> {
        let mut display = Self {
            out,
            json,
            color: term::use_color(json),
            computing: false,
            width: term::resolve_width(None),
            game: None,
            event: None,
            warnings: BTreeSet::new(),
        };
        if json {
            writeln!(display.out, "{}", connected_payload(SCENARIO_KEY))?;
        } else {
            let mode = if live { "在线模式" } else { "局包回放" };
            display.line(
                "1;96",
                &format!("无人岛 AI · 台服   {mode}   v{}", env!("CARGO_PKG_VERSION")),
            )?;
            if live {
                display.line("90", "等待 URA 小黑板传入育成数据…    Ctrl+C 退出")?;
            }
        }
        display.out.flush()?;
        Ok(display)
    }

    // 先按显示宽度分行再着色，保证每行独立结束背景色。
    fn line(&mut self, color: &str, text: &str) -> Result<()> {
        for part in term::wrap_display(text, self.width) {
            if self.color && !color.is_empty() {
                writeln!(self.out, "\x1b[{color}m{part}\x1b[0m")?;
            } else {
                writeln!(self.out, "{part}")?;
            }
        }
        Ok(())
    }

    fn paint(&self, text: &str, code: &str) -> String {
        if self.color && !code.is_empty() {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    // 分段着色的一行放得下时原样输出，放不下时整行单色换行。
    fn segments(&mut self, parts: &[(&str, &str)], fallback: &str) -> Result<()> {
        let plain: String = parts.iter().map(|(text, _)| *text).collect();
        if term::text_width(&plain) > self.width {
            return self.line(fallback, &plain);
        }
        let painted: String = parts.iter().map(|(text, code)| self.paint(text, code)).collect();
        writeln!(self.out, "{painted}")?;
        Ok(())
    }

    // 局号和马娘名只在换局时显示一次，每帧的回合分隔线由面板或事件标题输出。
    // 新局首帧是事件时还拿不到马娘名，这一行只写局号。
    fn game(&mut self, id: u64, uma: Option<&str>) -> Result<()> {
        self.width = term::resolve_width(None);
        if self.game == Some(id) {
            return Ok(());
        }
        self.game = Some(id);
        self.warnings.clear();
        let label = match uma {
            Some(name) => format!("══ 第 {id} 局  {name} "),
            None => format!("══ 第 {id} 局 "),
        };
        let line = "═".repeat(self.width.min(100).saturating_sub(term::text_width(&label)));
        self.line("90", &format!("{label}{line}"))
    }

    fn event_header(&mut self, day: i64, title: &str, after_action: bool, preview: bool) -> Result<()> {
        self.line("90", &board::rule(&board::turn_label(day), self.width))?;
        let timing = if after_action { "行动后" } else { "行动前" };
        let source = if preview { "奖励预览" } else { "未收到预览" };
        self.line("1;96", &format!("{timing}事件  {title}  ·  {source}"))
    }

    pub(super) fn preview(&mut self, id: u64, preview: Preview<'_>) -> Result<()> {
        if self.json {
            return Ok(());
        }
        let uma = match &preview {
            Preview::Board { input, .. } => Some(board::uma_name(input, self.width)?),
            Preview::Event { .. } => None,
        };
        self.game(id, uma.as_deref())?;
        let computing = match preview {
            Preview::Board {
                game,
                input,
                actions,
                searching,
            } => {
                let panel = board::render(game, input, actions, self.color, self.width)?;
                write!(self.out, "{panel}")?;
                searching
            }
            Preview::Event {
                day,
                title,
                after_action,
                preview,
                descriptions,
                effects,
                searching,
            } => {
                self.event_header(i64::from(day), title, after_action, preview)?;
                for (button, effect) in descriptions.iter().zip(effects) {
                    self.line("", &format!("  {button}"))?;
                    self.line("96", &format!("          {effect}"))?;
                }
                // 预览已经可见。计算期间到达的等价帧只补充变化的文字。
                self.event = Some(EventText {
                    title: title.to_owned(),
                    preview,
                    choices: descriptions
                        .iter()
                        .zip(effects)
                        .map(|(button, effect)| format!("  {button}  {effect}"))
                        .collect(),
                });
                searching
            }
        };
        if computing && self.color {
            let banner = "────────────────────────   AI计算中…";
            write!(self.out, "\x1b[96m{banner}\x1b[0m")?;
            self.computing = true;
        }
        self.out.flush()?;
        Ok(())
    }

    // 只清除彩色终端中尚未换行的计算提示。若搜索期间已切帧，同样不留下旧提示。
    pub(super) fn clear_progress(&mut self) -> Result<()> {
        if self.computing {
            write!(self.out, "\r\x1b[2K")?;
            self.computing = false;
            self.out.flush()?;
        }
        Ok(())
    }

    fn event_text(&mut self, payload: &Value, repeat: bool) -> Result<()> {
        let extra = &payload["scenario_extra"];
        let current = EventText {
            title: extra["story_title"].as_str().context("缺少事件名称")?.to_owned(),
            preview: extra["has_preview"] == true,
            choices: payload["candidate_descriptions"]
                .as_array()
                .context("缺少事件按钮")?
                .iter()
                .enumerate()
                .map(|(i, button)| {
                    let label = button.as_str().context("缺少按钮文字")?;
                    let effect = extra["effects"][i].as_str().context("缺少按钮效果")?;
                    Ok(format!("  {label}  {effect}"))
                })
                .collect::<Result<_>>()?,
        };
        if let Some(old) = self.event.take()
            && old != current
        {
            let status = if current.preview {
                "奖励预览已确认"
            } else {
                "未收到奖励预览"
            };
            let note = if repeat { "，建议不变" } else { "" };
            self.line("96", &format!("  · {}  {status}{note}", current.title))?;
            for (i, choice) in current.choices.iter().enumerate() {
                if old.choices.get(i) != Some(choice) {
                    self.line("96", choice)?;
                }
            }
        }
        self.event = Some(current);
        Ok(())
    }

    pub(super) fn write(&mut self, frame: &FrameOutput) -> Result<()> {
        self.clear_progress()?;
        let payload = &frame.payload;
        if self.json {
            writeln!(self.out, "{payload}")?;
        } else {
            match payload["type"].as_str() {
                Some("decision") => {
                    let repeat = matches!(frame.stats, FrameStats::Repeat);
                    if payload["decision_kind"] == "event" {
                        self.event_text(payload, repeat)?;
                    } else {
                        self.event = None;
                    }
                    if !repeat {
                        self.decision(frame)?;
                    } else if payload["scenario_extra"]["luck"]["reused"] == false {
                        self.luck(&payload["scenario_extra"])?;
                    }
                }
                Some("error") => self.error(payload)?,
                Some("info") if payload["event"] == "frame_skipped" => {
                    if let Some(id) = payload["single_mode_chara_id"].as_u64() {
                        self.game(id, None)?;
                    }
                    let day = payload["turn"].as_i64().context("缺少事件回合")? + 1;
                    let title = payload["story_title"].as_str().unwrap_or("待选事件");
                    let reason = payload["reason"].as_str().unwrap_or("缺少选项效果");
                    let after_action = payload["after_action"].as_bool().context("缺少事件时点")?;
                    let preview = payload["has_preview"].as_bool().context("缺少奖励预览标记")?;
                    self.event_header(day, title, after_action, preview)?;
                    if let Some(buttons) = payload["candidate_descriptions"].as_array() {
                        for (i, label) in buttons.iter().enumerate() {
                            if let Some(button) = label.as_str() {
                                self.line("", &format!("  {button}"))?;
                            }
                            if let Some(effect) = payload["effects"][i].as_str() {
                                self.line("96", &format!("          {effect}"))?;
                            }
                        }
                    }
                    self.line("93", &format!("本次无建议（{reason}）"))?;
                }
                Some("final") => {
                    let day = payload["turn"].as_i64().context("缺少终局回合")? + 1;
                    let pt = &payload["skill_pt"];
                    self.line("92", &format!("【终局】T{day}  育成结束  购买技能前剩余 {pt} Pt"))?;
                }
                _ => {}
            }
        }
        self.out.flush()?;
        Ok(())
    }

    fn error(&mut self, payload: &Value) -> Result<()> {
        if let Some(id) = payload["single_mode_chara_id"].as_u64() {
            self.game(id, None)?;
        }
        let turn = payload["turn"]
            .as_u64()
            .and_then(|t| t.checked_add(1))
            .map_or_else(String::new, |day| format!("T{day:02}  "));
        let message = payload["message"].as_str().unwrap_or("读取失败");
        self.line("91", &format!("【{turn}本帧无建议】{message}"))?;
        let diff = &payload["error"]["details"]["mismatches"][0];
        if let Some(field) = diff["field"].as_str() {
            let detail = format!(
                "指令 {} 的 {field}  游戏 {}  本地 {}",
                diff["command_id"], diff["expected"], diff["actual"]
            );
            self.line("93", &detail)?;
        }
        Ok(())
    }

    fn decision(&mut self, frame: &FrameOutput) -> Result<()> {
        let payload = &frame.payload;
        let extra = &payload["scenario_extra"];
        let first = usize::try_from(payload["action_index"].as_u64().context("缺少建议下标")?)?;
        let selected = label(frame, first)?;
        let scores = payload["candidate_scores"].as_array().context("缺少候选分数")?;
        let leaders = extra["best_indices"].as_array().filter(|rows| rows.len() > 1);
        self.luck(extra)?;
        let headline = if let Some(indices) = leaders {
            let places: Vec<_> = indices
                .iter()
                .filter_map(Value::as_u64)
                .map(|i| (i + 1).to_string())
                .collect();
            format!("▶ 并列：选项 {}", places.join("、"))
        } else {
            format!("▶ {selected}")
        };
        let mut details = Vec::new();
        if let FrameStats::Plans { cost, remaining, .. } = &frame.stats {
            details.push(format!("花费{cost}Pt  余额{remaining}Pt"));
        }
        let score = scores.get(first).and_then(Value::as_f64);
        if let (Some(expected), Some(rank)) = (extra["expected_score"].as_i64(), extra["expected_rank"].as_str()) {
            if let Some(rounded) = score.map(|mean| mean.round() as i64).filter(|&mean| mean != expected) {
                details.push(format!("搜索分 {rounded}"));
            }
            details.push(format!("{expected} {rank}"));
        } else if extra["decision_source"] == "forced_single" {
            details.push("唯一可选".into());
        } else {
            details.push("基策".into());
        }
        let detail = details.join("  ");
        let emphasis = if leaders.is_some() { "1;96" } else { "41;93" };
        if term::text_width(&headline) + 2 + term::text_width(&detail) <= self.width {
            self.segments(
                &[(headline.as_str(), emphasis), ("  ", ""), (detail.as_str(), "96")],
                emphasis,
            )?;
        } else {
            self.line(emphasis, &headline)?;
            self.line("96", &format!("  {detail}"))?;
        }
        if let Some(mean) = score {
            self.alternatives(frame, first, selected, mean, scores)?;
        } else if let Some(estimates) = extra["baseline_scores"].as_array() {
            let best = estimates.get(first).and_then(Value::as_f64).context("缺少基策估值")?;
            self.alternatives(frame, first, selected, best, estimates)?;
        }
        if let Some(warnings) = extra["diagnostics"]["warnings"].as_array() {
            let mut notes = Vec::new();
            for message in warnings.iter().filter_map(Value::as_str) {
                let inherited = message.starts_with("inherit_blue") || message.starts_with("extra_count");
                if (!inherited && payload["decision_kind"] == "event") || self.warnings.insert(message.to_owned()) {
                    notes.push(match message {
                        "inherit_blue 未知，按零蓝星推演" => "蓝因子星数未知，按零星推演",
                        "extra_count 缺省，使用 ai_config.toml 的继承加值" => "继承加值取配置默认值",
                        _ => message,
                    });
                }
            }
            if !notes.is_empty() {
                self.line("90", &format!("  · {}", notes.join("  ")))?;
            }
        }
        Ok(())
    }

    // 运气放在建议之前，整行灰色，只给累计值上色。
    fn luck(&mut self, extra: &Value) -> Result<()> {
        let Some(total) = extra["pure_luck_total"].as_i64() else {
            return Ok(());
        };
        let delta = extra["pure_luck_delta"]
            .as_i64()
            .map_or_else(|| "—".into(), |d| format!("{d:+}"));
        let skill = extra["skill_gain_total"].as_i64().context("缺少操作收益")?;
        let note = match extra["luck"]["previous_choice"].as_str() {
            Some("unmatched") => "  上次实选未匹配，本段未计",
            Some("unavailable") => "  上次实选无法复评，本段未计",
            Some("start") if extra["luck"]["mid_entry"] == true => "  从本回合起算",
            _ => "",
        };
        let color = if total < 0 { "91" } else { "92" };
        let value = format!("{total:+}");
        let rest = format!("  本轮 {delta}  操作 {skill:+}{note}");
        self.segments(&[("运气 ", "90"), (value.as_str(), color), (rest.as_str(), "90")], "90")
    }

    // 首选由搜索器决定，风险重排时它可能不是均分最高的一项。
    fn alternatives(
        &mut self,
        frame: &FrameOutput,
        first: usize,
        selected: String,
        base: f64,
        scores: &[Value],
    ) -> Result<()> {
        let leaders = frame.payload["scenario_extra"]["best_indices"].as_array();
        let mut others = scores
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != first && !leaders.is_some_and(|rows| rows.iter().any(|v| v == i)))
            .filter_map(|(i, score)| Some((i, score.as_f64()?)))
            .collect::<Vec<_>>();
        others.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut seen = BTreeSet::from([selected]);
        let mut ranked = Vec::new();
        for (i, score) in others {
            let name = label(frame, i)?;
            if seen.insert(name.clone()) {
                ranked.push((i, name, (score - base).round() as i64));
                if ranked.len() == 4 && frame.payload["decision_kind"] != "event" {
                    break;
                }
            }
        }
        let widest = ranked
            .iter()
            .map(|(_, name, _)| term::text_width(name))
            .max()
            .unwrap_or(0);
        for (i, name, diff) in ranked {
            let pad = if widest + 8 <= self.width {
                " ".repeat(widest.saturating_sub(term::text_width(&name)))
            } else {
                String::new()
            };
            let row = format!("  {name}{pad}  {diff:+5}");
            let color = if diff > 0 {
                "36"
            } else if diff <= -500 {
                "90"
            } else {
                "37"
            };
            let FrameStats::Actions(terminal) = &frame.stats else {
                self.line(color, &row)?;
                continue;
            };
            let chosen = terminal.get(first).context("缺少首选终局统计")?;
            let current = terminal.get(i).context("缺少候选终局统计")?;
            let delta = ["速", "耐", "力", "根", "智", "Pt"]
                .iter()
                .enumerate()
                .map(|(axis, key)| format!("{key}{:+}", (current[axis] - chosen[axis]).round() as i64))
                .collect::<Vec<_>>()
                .join(" ");
            if term::text_width(&row) + 3 + term::text_width(&delta) <= self.width {
                self.segments(&[(row.as_str(), color), ("   ", ""), (delta.as_str(), "90")], color)?;
            } else {
                self.line(color, &row)?;
                self.line("90", &format!("    {delta}"))?;
            }
        }
        Ok(())
    }

    pub(super) fn summary(&mut self, decisions: usize, finals: usize, errors: usize, skipped: usize) -> Result<()> {
        if !self.json {
            self.line(
                "96",
                &format!("回放结束  决策 {decisions}  跳过 {skipped}  终局 {finals}  失败 {errors}"),
            )?;
            self.out.flush()?;
        }
        Ok(())
    }
}

fn label(frame: &FrameOutput, index: usize) -> Result<String> {
    if let FrameStats::Plans { plans, .. } = &frame.stats {
        let plan = plans.get(index).context("缺少候选计划")?;
        let steps = plan
            .targets()
            .iter()
            .copied()
            .map(board::target)
            .collect::<Result<Vec<_>>>()?;
        ensure!(!steps.is_empty(), "计划没有目标");
        return Ok(steps.join(" → "));
    }
    let label = frame.payload["candidate_descriptions"][index]
        .as_str()
        .context("缺少候选名称")?;
    Ok(label.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn progress_is_erasable_and_only_shown_for_active_searches() -> Result<()> {
        for (color, searching) in [(true, false), (false, true), (true, true)] {
            let mut out = Vec::new();
            let mut display = Display::start(&mut out, false, false)?;
            display.color = color;
            display.preview(
                7,
                Preview::Event {
                    day: 4,
                    title: "事件",
                    after_action: false,
                    preview: true,
                    descriptions: &[],
                    effects: &[],
                    searching,
                },
            )?;
            display.clear_progress()?;
            let text = String::from_utf8(out)?;
            assert_eq!(text.contains("AI计算中…"), color && searching);
            assert_eq!(text.contains("\r\x1b[2K"), color && searching);
        }
        Ok(())
    }

    #[test]
    fn skipped_and_ranked_events_share_timing_and_preview_titles() -> Result<()> {
        for (after, preview, title) in [
            (false, false, "行动前事件  雨  ·  未收到预览"),
            (true, true, "行动后事件  雨  ·  奖励预览"),
        ] {
            let mut out = Vec::new();
            let mut display = Display::start(&mut out, false, false)?;
            display.color = false;
            display.preview(
                7,
                Preview::Event {
                    day: 12,
                    title: "雨",
                    after_action: after,
                    preview,
                    descriptions: &[],
                    effects: &[],
                    searching: false,
                },
            )?;
            display.write(&FrameOutput::from(json!({
                "type": "info", "event": "frame_skipped", "turn": 11,
                "story_title": "雨", "after_action": after, "has_preview": preview,
                "reason": "无法比较"
            })))?;
            let text = String::from_utf8(out)?;
            assert_eq!(text.matches(title).count(), 2, "{text}");
            assert_eq!(text.matches("── T12 第一年 ─").count(), 2, "{text}");
            assert_eq!(text.matches("第 7 局").count(), 1, "{text}");
            assert!(text.contains("本次无建议（无法比较）"));
        }
        Ok(())
    }

    #[test]
    fn displayed_and_compared_search_means_use_the_same_rounding() -> Result<()> {
        for (mean, expected, label) in [(100.5, 100, "搜索分 101"), (-2.5, 100, "搜索分 -3"), (100.5, 101, "")] {
            let mut out = Vec::new();
            let mut display = Display::start(&mut out, false, false)?;
            display.color = false;
            display.write(&FrameOutput::from(json!({
                "type": "decision", "turn": 1, "decision_kind": "train", "action_index": 0,
                "candidate_descriptions": ["休息"], "candidate_scores": [mean], "candidate_n": 5,
                "scenario_extra": {"expected_score": expected, "expected_rank": "G"}
            })))?;
            let text = String::from_utf8(out)?;
            assert_eq!(text.contains("搜索分"), !label.is_empty());
            assert!(text.contains(label), "{text}");
        }
        Ok(())
    }

    #[test]
    fn luck_precedes_the_pick_and_alternatives_show_bare_differences() -> Result<()> {
        let plain = [
            "运气 -99  本轮 +122  操作 +2561",
            "▶ 根训练  41609 UC1",
            "  休息       +215   速+17 耐+11 力-3 根-6 智+12 Pt+9",
            "  普通外出   +123   速+10 耐+8 力-3 根-10 智+14 Pt+4",
        ];
        let painted = [
            "\x1b[90m运气 \x1b[0m\x1b[91m-99\x1b[0m\x1b[90m  本轮 +122  操作 +2561\x1b[0m",
            "\x1b[41;93m▶ 根训练\x1b[0m  \x1b[96m41609 UC1\x1b[0m",
            "\x1b[36m  休息       +215\x1b[0m   \x1b[90m速+17 耐+11 力-3 根-6 智+12 Pt+9\x1b[0m",
            "\x1b[36m  普通外出   +123\x1b[0m   \x1b[90m速+10 耐+8 力-3 根-10 智+14 Pt+4\x1b[0m",
        ];
        for (color, expected) in [(false, plain), (true, painted)] {
            let mut out = Vec::new();
            let mut display = Display::start(&mut out, false, false)?;
            display.color = color;
            display.width = 120;
            display.write(&FrameOutput {
                payload: json!({
                    "type": "decision", "turn": 30, "decision_kind": "train", "action_index": 0,
                    "candidate_descriptions": ["根训练", "休息", "普通外出"],
                    "candidate_scores": [41609.0, 41824.0, 41732.0], "candidate_n": 2048,
                    "scenario_extra": {
                        "expected_score": 41609, "expected_rank": "UC1",
                        "pure_luck_total": -99, "pure_luck_delta": 122, "skill_gain_total": 2561
                    }
                }),
                stats: FrameStats::Actions(vec![
                    [0.0; 6],
                    [17.0, 11.0, -3.0, -6.0, 12.0, 9.0],
                    [10.0, 8.0, -3.0, -10.0, 14.0, 4.0],
                ]),
            })?;
            let text = String::from_utf8(out)?;
            let lines: Vec<_> = text.lines().skip(1).collect();
            assert_eq!(lines, expected, "{text:?}");
        }
        Ok(())
    }
}

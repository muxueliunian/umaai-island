//! 终端在搜索前展示核验后的面板，搜索完成且局面仍有效时才显示建议。

use std::collections::BTreeSet;
use std::io::Write;

use anyhow::{Context, Result, ensure};
use island_ai::SCENARIO_KEY;
use island_ai::pioneer::PioneerDecision;
use island_core::{Action, IslandGame};
use serde_json::Value;
use umaai::protocol::connected_payload;
use umaai_cli::render::term;

use super::board;
use crate::bridge::{FrameOutput, FrameStats};

pub(super) struct Display<'a> {
    out: &'a mut dyn Write,
    json: bool,
    color: bool,
    computing: bool,
    width: usize,
    game: Option<u64>,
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

    fn header(&mut self, id: u64) -> Result<()> {
        if self.game != Some(id) {
            self.game = Some(id);
            self.warnings.clear();
        }
        self.width = term::resolve_width(None);
        let label = format!("══ 第 {id} 局 ");
        let line = "═".repeat(self.width.min(100).saturating_sub(term::text_width(&label)));
        self.line("90", &format!("{label}{line}"))
    }

    pub(super) fn board(
        &mut self,
        id: u64,
        game: &IslandGame,
        input: &PioneerDecision,
        actions: &[Action],
    ) -> Result<()> {
        if self.json {
            return Ok(());
        }
        self.header(id)?;
        let panel = board::render(game, input, actions, self.color, self.width)?;
        write!(self.out, "{panel}")?;
        if actions.len() > 1 {
            let banner = "────────────────────────   AI计算中…";
            if self.color {
                write!(self.out, "\x1b[96m{banner}\x1b[0m")?;
                self.computing = true;
            } else {
                self.line("", banner)?;
            }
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

    pub(super) fn write(&mut self, frame: &FrameOutput) -> Result<()> {
        self.clear_progress()?;
        let payload = &frame.payload;
        if self.json {
            writeln!(self.out, "{payload}")?;
        } else {
            match payload["type"].as_str() {
                Some("decision") => self.decision(frame)?,
                Some("error") => self.error(payload)?,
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
            self.header(id)?;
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
        let stage = if payload["decision_kind"] == "plan" {
            "建设"
        } else {
            "行动"
        };
        let day = payload["turn"].as_i64().context("缺少回合")? + 1;
        let scores = payload["candidate_scores"].as_array().context("缺少候选分数")?;
        let headline = format!("[回合 {day} {stage}] 首选：{selected}");
        let mut details = Vec::new();
        if let FrameStats::Plans { cost, remaining, .. } = &frame.stats {
            details.push(format!("花费{cost}Pt  余额{remaining}Pt"));
        }
        let score = scores.get(first).and_then(Value::as_f64);
        if let Some(mean) = score {
            details.push(format!("预估{mean:.0}  采样{}", payload["candidate_n"]));
        } else if extra["decision_source"] == "forced_single" {
            details.push("唯一可选".into());
        } else {
            details.push("基策".into());
        }
        let detail = details.join("  ");
        let full = format!("{headline}  {detail}");
        if term::text_width(&full) <= self.width {
            self.line("41;93", &full)?;
        } else {
            self.line("41;93", &headline)?;
            self.line("96", &format!("  {detail}"))?;
        }
        if let Some(mean) = score {
            self.alternatives(frame, first, selected, mean, scores)?;
        }
        if let Some(warnings) = extra["diagnostics"]["warnings"].as_array() {
            let mut notes = Vec::new();
            for message in warnings.iter().filter_map(Value::as_str) {
                if self.warnings.insert(message.to_owned()) {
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

    // 首选由搜索器决定，风险重排时它可能不是均分最高的一项。
    fn alternatives(
        &mut self,
        frame: &FrameOutput,
        first: usize,
        selected: String,
        base: f64,
        scores: &[Value],
    ) -> Result<()> {
        let mut others = scores
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != first)
            .filter_map(|(i, score)| Some((i, score.as_f64()?)))
            .collect::<Vec<_>>();
        others.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut seen = BTreeSet::from([selected]);
        let mut ranked = Vec::new();
        for (i, score) in others {
            let name = label(frame, i)?;
            if seen.insert(name.clone()) {
                ranked.push((i, name, (score - base).round() as i64));
                if ranked.len() == 4 {
                    break;
                }
            }
        }
        let widest = ranked
            .iter()
            .map(|(_, name, _)| term::text_width(name))
            .max()
            .unwrap_or(0);
        for (n, (i, name, diff)) in ranked.into_iter().enumerate() {
            let rank = n + 2;
            let mut row = if self.width >= 80 && widest + 20 <= self.width {
                let pad = " ".repeat(widest.saturating_sub(term::text_width(&name)));
                format!("#{rank}  {name}{pad}  比首选{diff:+6}")
            } else {
                format!("#{rank} {name}  比首选{diff:+}")
            };
            if let FrameStats::Actions(terminal) = &frame.stats {
                let chosen = terminal.get(first).context("缺少首选终局统计")?;
                let current = terminal.get(i).context("缺少候选终局统计")?;
                let delta = ["速", "耐", "力", "根", "智", "Pt"]
                    .iter()
                    .enumerate()
                    .map(|(axis, key)| {
                        let change = (current[axis] - chosen[axis]).round() as i64;
                        if self.width >= 80 {
                            format!("{key}{change:+4}")
                        } else {
                            format!("{key}{change:+}")
                        }
                    })
                    .collect::<Vec<_>>();
                let detail = format!("终局差 {}", delta.join(" "));
                if term::text_width(&row) + 2 + term::text_width(&detail) <= self.width {
                    row.push_str("  ");
                } else {
                    row.push_str("\n    ");
                }
                row.push_str(&detail);
            }
            let color = if diff > 0 {
                "36"
            } else if diff <= -500 {
                "90"
            } else {
                "37"
            };
            self.line(color, &row)?;
        }
        Ok(())
    }

    pub(super) fn summary(&mut self, decisions: usize, finals: usize, errors: usize) -> Result<()> {
        if !self.json {
            self.line(
                "96",
                &format!("回放结束  决策 {decisions}  终局 {finals}  失败 {errors}"),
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
    let action = &frame.payload["scenario_extra"]["diagnostics"]["candidates"][index]["action"];
    if frame.payload["action_index"] == index
        && let Some(id) = action["program_id"].as_u64()
    {
        return Ok(format!("{label}（赛事编号 {id}）"));
    }
    Ok(label.to_owned())
}

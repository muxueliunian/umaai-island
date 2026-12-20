//! 小黑板决策前的只读面板。展示本回合已核对的局面和合法候选，不执行搜索或动作。

use std::fmt::Write;

use anyhow::{Context, Result, ensure};
use island_ai::pioneer::PioneerDecision;
use island_core::game::restore::{OnlineFrame, PlanningInput};
use island_core::{Action, IslandGame, TrainingPreview};
use umaai_cli::render::{table::Grid, term};
use umaai_core::Data;
use umasim::game::Game;

const FACILITIES: [&str; 6] = ["速", "耐", "力", "根", "智", "海之家"];

struct Board<'a> {
    game: &'a IslandGame,
    frame: &'a OnlineFrame,
    color: bool,
    width: usize,
}

pub(super) fn render(
    game: &IslandGame,
    input: &PioneerDecision,
    actions: &[Action],
    color: bool,
    width: usize,
) -> Result<String> {
    let board = Board {
        game,
        frame: &input.frame,
        color,
        width: width.max(term::MIN_WIDTH),
    };
    let mut out = String::new();
    board.header(&mut out, actions, input.planning.is_some())?;
    board.resources(&mut out)?;
    if let Some(plan) = &input.planning {
        board.planning(&mut out, plan)?;
    } else {
        board.training(&mut out, actions)?;
    }
    Ok(out)
}

/// 育成马娘名，窄于 80 列时用简称。
pub(super) fn uma_name(input: &PioneerDecision, width: usize) -> Result<String> {
    let uma = Data::get()?.get_uma(input.frame.deck.uma_id)?;
    Ok(if width < 80 { uma.short_name() } else { &uma.name }.to_owned())
}

/// 回合序号和所在年份，如 `T31 第二年`。
pub(super) fn turn_label(day: i64) -> String {
    let year = match day {
        1..=24 => "第一年",
        25..=48 => "第二年",
        49..=72 => "第三年",
        _ => "URA",
    };
    format!("T{day:02} {year}")
}

/// 每帧开头的分隔线，最长画到 100 列。
pub(super) fn rule(label: &str, width: usize) -> String {
    let head = format!("── {label} ");
    let fill = width.min(100).saturating_sub(term::text_width(&head));
    format!("{head}{}", "─".repeat(fill))
}

fn facility(state: u16) -> Result<String> {
    let route = match state % 10 {
        0 => "",
        1 => "本能",
        2 => "熟练",
        _ => anyhow::bail!("未知设施路线 {state}"),
    };
    Ok(format!("Lv{}{route}", state / 10 % 10))
}

fn slot(state: u16) -> Result<usize> {
    let slot = usize::from(state / 100).checked_sub(101).context("设施编号越界")?;
    ensure!(slot < FACILITIES.len(), "未知设施");
    Ok(slot)
}

pub(super) fn target(state: u16) -> Result<String> {
    Ok(format!("{}{}", FACILITIES[slot(state)?], facility(state)?))
}

// 以完整词组为单位测量，颜色控制序列和「发展+109」这样的数值不会从中间断开。
fn wrap(text: &str, width: usize) -> String {
    let mut result = String::new();
    let mut used = 0;
    let mut spaces = 0;
    for word in text.split(' ') {
        if !word.is_empty() {
            let size = term::text_width(word);
            if used > 0 && used + spaces + size > width {
                result.push('\n');
                used = 0;
                spaces = 0;
            }
            result.extend(std::iter::repeat_n(' ', spaces));
            result.push_str(word);
            used += spaces + size;
            spaces = 0;
        }
        spaces += 1;
    }
    result
}

impl Board<'_> {
    fn paint(&self, text: impl AsRef<str>, code: &str) -> String {
        if self.color && !code.is_empty() {
            format!("\x1b[{code}m{}\x1b[0m", text.as_ref())
        } else {
            text.as_ref().to_owned()
        }
    }

    fn line(&self, out: &mut String, text: &str) {
        out.push_str(&wrap(text, self.width));
        out.push('\n');
    }

    fn header(&self, out: &mut String, actions: &[Action], plan: bool) -> Result<()> {
        let data = Data::get()?;
        let state = &self.frame.state;
        let mut title = turn_label(i64::from(state.turn));
        if let Some(stage) = self.stage(actions, plan)? {
            write!(title, " · {stage}")?;
        }
        self.line(out, &self.paint(rule(&title, self.width), "90"));

        let mood = usize::try_from(state.motivation)?.checked_sub(1).context("干劲越界")?;
        let name = data.consts.motivation_names.get(mood).context("缺少干劲名称")?;
        let mood = self.paint(name, ["31", "90", "", "32", "92"].get(mood).copied().unwrap_or(""));
        let vital_color = match state.vital * 100 / state.max_vital.max(1) {
            ..=34 => "31",
            35..=49 => "93",
            _ => "32",
        };
        let vital = self.paint(format!("体力 {}/{}", state.vital, state.max_vital), vital_color);
        let status = FACILITIES
            .iter()
            .zip(state.five_status)
            .zip(state.five_status_limit)
            .map(|((axis, n), cap)| self.paint(format!("{axis}{n}"), if n * 10 >= cap * 9 { "93" } else { "" }))
            .collect::<Vec<_>>();
        self.line(
            out,
            &format!("{vital}  {mood}  Pt {}    {}", state.skill_pt, status.join("  ")),
        );
        Ok(())
    }

    // 普通行动回合不加标签，可选动作会出现在搜索排名里。
    fn stage(&self, actions: &[Action], plan: bool) -> Result<Option<String>> {
        let (name, race) = if plan {
            ("建设规划", None)
        } else if actions.contains(&Action::FinalRace) {
            ("决赛系列", Some(Action::FinalRace))
        } else if actions.contains(&Action::TargetRace) {
            ("目标赛", Some(Action::TargetRace))
        } else if matches!(self.frame.state.turn, 37..=40 | 61..=64) {
            ("岛合宿", None)
        } else {
            return Ok(None);
        };
        let mut stage = name.to_owned();
        if let Some(race) = race {
            let id = self.game.online_race_program(&race)?;
            let goal = self
                .frame
                .home_constraints
                .goal_due
                .filter(|g| g.program_id == Some(id));
            match goal.map(|g| g.condition_value_1) {
                None => {}
                Some(0) => stage.push_str(" 参赛"),
                Some(1) => stage.push_str(" 第1名"),
                Some(rank) => write!(stage, " 前{rank}名")?,
            }
        }
        Ok(Some(stage))
    }

    fn resources(&self, out: &mut String) -> Result<()> {
        let view = self.game.view().construction.context("缺少无人岛建设状态")?;
        let progress = &self.frame.construction;
        let mut parts = Vec::new();
        if let Some(period) = progress.period {
            let half = progress.gain_shima_training_pt_array.first().context("缺少建设节点")?;
            let status = if view.settled == view.budget {
                "已满额".to_owned()
            } else if view.settled > 0 {
                "已过半".to_owned()
            } else if view.points >= *half {
                "待结算".to_owned()
            } else {
                format!("下一节点 {half}")
            };
            parts.push(format!("第{period}期  发展 {}/{}  {status}", view.points, view.budget));
        } else {
            parts.push("评价会结束".to_owned());
        }
        parts.push(self.paint(
            format!("岛训券 {}", view.tickets),
            if view.tickets > 0 { "93" } else { "90" },
        ));
        if let Some(tucker) = &self.frame.tucker {
            let stage = match tucker.stage {
                0 => "未相遇".to_owned(),
                1 => "已相遇".to_owned(),
                2 => format!("外出 {}/5", tucker.outgoing_used),
                _ => "已离场".to_owned(),
            };
            parts.push(self.paint(format!("塔克{stage}"), "32"));
        }
        self.line(out, &parts.join("    "));

        let pending = view
            .plan
            .iter()
            .filter(|id| !view.facilities.contains(id))
            .map(|&id| target(id))
            .collect::<Result<Vec<_>>>()?;
        if !pending.is_empty() {
            self.line(out, &self.paint(format!("待建 {}", pending.join(" → ")), "90"));
        }
        Ok(())
    }

    // 训练等级随训练次数增长，设施等级来自建设，两者分两行显示。未建设施不占第二行。
    fn headings(&self, training: bool) -> Result<Vec<String>> {
        let view = self.game.view().construction.context("缺少无人岛建设状态")?;
        let mut built = [None; 6];
        for state in view.facilities {
            if state / 10 % 10 > 0 {
                built[slot(state)?] = Some(state);
            }
        }
        FACILITIES
            .iter()
            .zip(built)
            .enumerate()
            .map(|(i, (name, state))| {
                let mut head = (*name).to_owned();
                if training && let Some(level) = self.frame.state.training_levels.get(i) {
                    write!(head, " Lv{level}")?;
                }
                if let Some(state) = state {
                    write!(head, "\n{}", self.paint(format!("设施{}", facility(state)?), "90"))?;
                }
                Ok(head)
            })
            .collect()
    }

    fn members(&self, pos: usize, compact: bool) -> Result<String> {
        let state = &self.frame.state;
        let seat = state.seats.get(pos).context("训练位越界")?;
        let mut lines = Vec::new();
        for &slot in &seat.cards {
            let card = self.game.deck().get(slot).context("支援卡槽位越界")?;
            let bond = state.bonds.get(slot).context("缺少卡片牵绊")?;
            let hint = state.hints.get(slot).context("缺少灵感标记")?;
            let shining = pos < 5 && self.game.is_shining_at(slot, pos);
            let mut name = if self
                .frame
                .tucker
                .as_ref()
                .is_some_and(|t| usize::from(t.card_slot) == slot)
            {
                "[友]塔克".to_owned()
            } else {
                card.data.short_name()
            };
            if compact && let Some((_, short)) = name.split_once(']') {
                name = short.to_owned();
            }
            let mark = if shining { "★" } else { "" };
            let code = if shining {
                "92"
            } else if card.data.card_type == 5 {
                "32"
            } else {
                "37"
            };
            if *bond < 100 {
                write!(name, " {bond}")?;
            }
            let body = self.paint(format!("{mark}{name}"), code);
            let flag = if *hint { self.paint("!", "93") } else { String::new() };
            lines.push(format!("{flag}{body}"));
        }
        let positions = &state.noncard_positions;
        let bonds = &state.noncard_bonds;
        for (name, at, bond) in [
            ("理事长", positions.yayoi, bonds.yayoi),
            ("记者", positions.reporter, bonds.reporter),
        ] {
            if at.map(usize::from) == Some(pos) {
                let label = if bond < 100 {
                    format!("{name} {bond}")
                } else {
                    name.to_owned()
                };
                lines.push(self.paint(label, "90"));
            }
        }
        if seat.pj > 0 {
            lines.push(self.paint(format!("PJ ×{}", seat.pj), "90"));
        }
        Ok(if lines.is_empty() {
            "—".into()
        } else {
            lines.join("\n")
        })
    }

    fn gains(&self, preview: &TrainingPreview, width: usize) -> String {
        let mut parts = Vec::new();
        for (i, axis) in FACILITIES.iter().take(5).enumerate() {
            let gain = preview.lower[i] + preview.upper[i];
            if gain != 0 {
                parts.push(format!("{axis}{gain:+}"));
            }
        }
        parts.push(format!("Pt{:+}", preview.lower[5] + preview.upper[5]));
        if self.frame.construction.period.is_some() {
            parts.push(self.paint(format!("发展+{}", preview.development), "96"));
        }
        wrap(&parts.join(" "), width)
    }

    // 失败率为零时只显示体力变化。
    fn cost(&self, preview: &TrainingPreview, width: usize) -> String {
        let vital = if preview.vitality > 0 { "32" } else { "" };
        let energy = self.paint(format!("体{:+}", preview.vitality), vital);
        if preview.failure_rate == 0 {
            return energy;
        }
        let risk = if preview.failure_rate < 10 { "93" } else { "31" };
        let failure = self.paint(format!("失败{}%", preview.failure_rate), risk);
        let separator = if width < 14 { "\n" } else { " " };
        format!("{energy}{separator}{failure}")
    }

    fn training(&self, out: &mut String, actions: &[Action]) -> Result<()> {
        if actions.iter().any(|a| matches!(a, Action::Train(_))) {
            let headings = self.headings(true)?;
            self.grid(out, &headings, true, |slot, width| {
                if slot == 5 {
                    return Ok((String::new(), String::new()));
                }
                let action = Action::Train(slot.try_into()?);
                if !actions.contains(&action) {
                    return Ok(("不可用".to_owned(), String::new()));
                }
                let preview = self.game.training_preview(&action)?;
                Ok((self.gains(&preview, width), self.cost(&preview, width)))
            })?;
        }
        if actions.contains(&Action::IslandTrain) {
            let preview = self.game.training_preview(&Action::IslandTrain)?;
            let title = self.paint("岛训练", "93");
            let gains = self.gains(&preview, usize::MAX);
            let cost = self.cost(&preview, self.width);
            self.line(out, &format!("{title}  {gains}  {cost}"));
        }
        Ok(())
    }

    fn planning(&self, out: &mut String, plan: &PlanningInput) -> Result<()> {
        let budget = self.paint(format!("预算 {} Pt", plan.planning_cost), "96");
        self.line(out, &format!("【可升级】{budget}  每项设施本期可升一次"));
        let headings = self.headings(false)?;
        self.grid(out, &headings, self.frame.state.turn == 3, |slot, width| {
            let mut options = Vec::new();
            for edge in &plan.legal_upgrades {
                if usize::from(edge.facility_id) == 101 + slot {
                    let text = format!("{} {}Pt", facility(edge.target_state_id)?, edge.cost);
                    options.push(term::wrap_display(&text, width).join("\n"));
                }
            }
            let upgrades = if options.is_empty() {
                "已满级".into()
            } else {
                options.join("\n")
            };
            Ok((upgrades, String::new()))
        })
    }

    // 表头和两行单元格共用同一列宽，只按表头首行补齐。小终端改为三列一组，防止缩到只剩单个汉字。
    fn grid(
        &self,
        out: &mut String,
        headings: &[String],
        show_members: bool,
        details: impl Fn(usize, usize) -> Result<(String, String)>,
    ) -> Result<()> {
        ensure!(headings.len() == 6, "训练面板需要六个位置");
        let columns = if self.width >= 79 { 6 } else { 3 };
        let width = ((self.width - 1) / columns - 3).min(19);
        for (part, names) in headings.chunks(columns).enumerate() {
            let slots = part * columns..(part + 1) * columns;
            let mut grid = Grid::new(names.iter().map(|name| {
                let (first, rest) = name.split_once('\n').unwrap_or((name, ""));
                let pad = " ".repeat(width.saturating_sub(term::text_width(first)));
                if rest.is_empty() {
                    format!("{first}{pad}")
                } else {
                    format!("{first}{pad}\n{rest}")
                }
            }));
            if show_members {
                grid.push(
                    slots
                        .clone()
                        .map(|slot| self.members(slot, width < 14))
                        .collect::<Result<Vec<_>>>()?,
                );
            }
            let rows = slots.map(|slot| details(slot, width)).collect::<Result<Vec<_>>>()?;
            let (gains, costs): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
            grid.push(gains);
            if costs.iter().any(|line| !line.is_empty()) {
                grid.push(costs);
            }
            writeln!(out, "{}", grid.render(self.width))?;
        }
        Ok(())
    }
}

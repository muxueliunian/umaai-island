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
        board.others(&mut out, actions)?;
    }
    Ok(out)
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

pub(super) fn target(state: u16) -> Result<String> {
    let slot = usize::from(state / 100).checked_sub(101).context("设施编号越界")?;
    let name = FACILITIES.get(slot).context("未知设施")?;
    Ok(format!("{name}{}", facility(state)?))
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
        let day = state.turn;
        let year = match day {
            1..=24 => "第一年",
            25..=48 => "第二年",
            49..=72 => "第三年",
            _ => "URA",
        };
        let stage = if plan {
            "建设规划"
        } else if actions.contains(&Action::FinalRace) {
            "决赛系列"
        } else if actions.contains(&Action::TargetRace) {
            "目标赛"
        } else if matches!(day, 37..=40 | 61..=64) {
            "岛合宿"
        } else if actions.contains(&Action::Race) {
            "行动 / 可自选比赛"
        } else {
            "行动"
        };
        let uma = data.get_uma(self.frame.deck.uma_id)?;
        let name = self.paint(if self.width < 80 { uma.short_name() } else { &uma.name }, "96");
        self.line(out, &format!("T{day:02}/78  {year}  {stage}  {name}"));

        let mood = usize::try_from(state.motivation)?.checked_sub(1).context("干劲越界")?;
        let label = data.consts.motivation_names.get(mood).context("缺少干劲名称")?;
        let mood = self.paint(label, ["31", "90", "", "32", "92"].get(mood).copied().unwrap_or(""));
        let vital_color = match state.vital * 100 / state.max_vital.max(1) {
            ..=34 => "31",
            35..=49 => "93",
            _ => "32",
        };
        let vital = self.paint(format!("体力 {}/{}", state.vital, state.max_vital), vital_color);
        self.line(
            out,
            &format!(
                "【数值】{vital}  干劲 {mood}  技能 Pt {}  粉丝 {}",
                state.skill_pt, state.fans
            ),
        );
        let status = FACILITIES
            .iter()
            .zip(state.five_status)
            .zip(state.five_status_limit)
            .map(|((axis, n), cap)| self.paint(format!("{axis}{n}/{cap}"), if n * 10 >= cap * 9 { "93" } else { "" }))
            .collect::<Vec<_>>();
        self.line(out, &format!("        {}", status.join("  ")));
        Ok(())
    }

    fn resources(&self, out: &mut String) -> Result<()> {
        let view = self.game.view().construction.context("缺少无人岛建设状态")?;
        let progress = &self.frame.construction;
        let mut status = if let Some(period) = progress.period {
            let half = progress.gain_shima_training_pt_array.first().context("缺少建设节点")?;
            let mut text = format!("第{period}期  发展 Pt {}/{}", view.points, view.budget);
            if view.settled == view.budget {
                text.push_str("  已满额");
            } else if view.settled > 0 {
                text.push_str("  已过半");
            } else if view.points >= *half {
                text.push_str("  待结算");
            } else {
                write!(text, "  下一节点 {half}")?;
            }
            text
        } else {
            "评价会结束".to_owned()
        };
        if let Some((period, result)) = view.last_result {
            let rating = if result == 2 { "大好评" } else { "好评" };
            write!(status, "  第{period}期{rating}")?;
        }
        let ticket = self.paint(
            format!("岛训券 {}", view.tickets),
            if view.tickets > 0 { "93" } else { "90" },
        );
        self.line(out, &format!("【无人岛】{status}  {ticket}"));

        let built = view.facilities.into_iter().map(target).collect::<Result<Vec<_>>>()?;
        let mut line = format!("【设施】{}", built.join("  "));
        if let Some(tucker) = &self.frame.tucker {
            let stage = match tucker.stage {
                0 => "未相遇".to_owned(),
                1 => "已相遇".to_owned(),
                2 => format!("外出 {}/5", tucker.outgoing_used),
                _ => "已离场".to_owned(),
            };
            write!(line, "  {}", self.paint(format!("塔克 {stage}"), "32"))?;
        }
        self.line(out, &line);
        if !view.plan.is_empty() {
            let mut ordered = Vec::new();
            for id in view.plan {
                let label = target(id)?;
                ordered.push(if view.facilities.contains(&id) {
                    self.paint(format!("✓{label}"), "92")
                } else {
                    label
                });
            }
            self.line(out, &format!("【建设】{}", ordered.join(" → ")));
        }
        Ok(())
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

    fn cost(&self, preview: &TrainingPreview, width: usize) -> String {
        let vital = if preview.vitality > 0 { "32" } else { "" };
        let energy = self.paint(format!("体{:+}", preview.vitality), vital);
        let risk = match preview.failure_rate {
            0 => "90",
            1..=9 => "93",
            _ => "31",
        };
        let failure = self.paint(format!("失败{}%", preview.failure_rate), risk);
        let separator = if width < 14 { "\n" } else { " " };
        format!("{energy}{separator}{failure}")
    }

    fn training(&self, out: &mut String, actions: &[Action]) -> Result<()> {
        if actions.iter().any(|a| matches!(a, Action::Train(_))) {
            let heading = FACILITIES
                .iter()
                .enumerate()
                .map(|(slot, name)| {
                    self.frame
                        .state
                        .training_levels
                        .get(slot)
                        .map_or_else(|| name.to_string(), |lv| format!("{name} Lv{lv}"))
                })
                .collect::<Vec<_>>();
            self.grid(out, &heading, true, |slot, width| {
                if slot == 5 {
                    let legend = format!("{}\n{}", self.paint("★ 友情", "92"), self.paint("! 灵感", "93"));
                    return Ok((legend, String::new()));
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
            let title = self.paint("【岛训练】", "93");
            let gains = self.gains(&preview, usize::MAX);
            let cost = self.cost(&preview, self.width);
            self.line(out, &format!("{title}{gains}  {cost}"));
        }
        Ok(())
    }

    fn planning(&self, out: &mut String, plan: &PlanningInput) -> Result<()> {
        let budget = self.paint(format!("预算 {} Pt", plan.planning_cost), "96");
        self.line(out, &format!("【可升级】{budget}  每项设施本期可升一次"));
        let headings = FACILITIES.map(str::to_owned);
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

    // 表头和两行单元格共用同一列宽。小终端改为三列一组，防止缩到只剩单个汉字。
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
                let pad = width.saturating_sub(term::text_width(name));
                format!("{name}{}", " ".repeat(pad))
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

    fn others(&self, out: &mut String, actions: &[Action]) -> Result<()> {
        let mut options = Vec::new();
        for action in actions {
            match action {
                Action::Train(_) | Action::IslandTrain | Action::Plan(_) => continue,
                Action::Race | Action::TargetRace | Action::FinalRace => {
                    let id = self.game.online_race_program(action)?;
                    let mut info = format!("{action} #{id}");
                    if let Some(goal) = self
                        .frame
                        .home_constraints
                        .goal_due
                        .filter(|g| g.program_id == Some(id))
                    {
                        match goal.condition_value_1 {
                            0 => info.push_str(" 参赛"),
                            1 => info.push_str(" 第1名"),
                            rank => write!(info, " 前{rank}名")?,
                        }
                    }
                    let gain = self.game.race_development_preview(action)?;
                    if gain > 0 {
                        write!(info, " 发展+{gain}")?;
                    }
                    options.push(info);
                }
                _ => options.push(action.to_string()),
            }
        }
        if !options.is_empty() {
            self.line(out, &format!("【动作】{}", options.join("  ")));
        }
        Ok(())
    }
}

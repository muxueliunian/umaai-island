//! 手动选择建设计划、行动和事件选项。

use std::collections::BTreeSet;
use std::io::{self, IsTerminal, Write};

use anyhow::{Context, Result, bail, ensure};
use island_core::{Action, IslandGame, Stage};
use rand::rngs::StdRng;
use umaai_core::Data;
use umaai_core::gamedata::{EventChoice, EventData};
use umasim::game::{Game, Trainer};

fn prompt<T>(label: &str, mut accept: impl FnMut(&str) -> Result<T>) -> Result<T> {
    let stdin = io::stdin();
    loop {
        print!("> {label}（q 退出） ");
        io::stdout().flush().context("刷新标准输出失败")?;
        let mut line = String::new();
        ensure!(stdin.read_line(&mut line)? > 0, "标准输入已关闭，缺少{label}");
        let text = line.trim();
        ensure!(!text.eq_ignore_ascii_case("q"), "手动训练员退出");
        match accept(text) {
            Ok(value) => return Ok(value),
            Err(err) if stdin.is_terminal() => eprintln!("{err:#}，请重新输入。"),
            Err(err) => return Err(err).with_context(|| format!("{label} 输入无效")),
        }
    }
}

fn parse_index(line: &str, len: usize) -> Result<usize> {
    let index = line.parse::<usize>().context("请输入行动或选项编号")?;
    ensure!(index < len, "请输入 0..{} 之间的编号", len.saturating_sub(1));
    Ok(index)
}

/// 通过终端选择当前阶段的合法动作与事件分支。
pub(super) struct ManualTrainer;

fn display_status(raw: i32) -> i32 {
    if raw > 1200 { 1200 + (raw - 1200) / 2 } else { raw }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PlanChoice {
    Submit(usize),
    Upgrade(u16),
}

// 只合并菜单中相同的下一项。每份可提交计划都保留原动作下标。
fn plan_choices(actions: &[Action], prefix: &[u16]) -> Vec<PlanChoice> {
    let mut choices = BTreeSet::new();
    for (index, action) in actions.iter().enumerate() {
        if let Action::Plan(plan) = action
            && let Some(rest) = plan.targets().strip_prefix(prefix)
        {
            choices.insert(match rest {
                [] => PlanChoice::Submit(index),
                [target, ..] => PlanChoice::Upgrade(*target),
            });
        }
    }
    choices.into_iter().collect()
}

fn target_label(target: u16) -> Result<String> {
    let name = match target / 100 {
        kind @ 101..=105 => Data::get()?.consts.train_name(usize::from(kind - 101)),
        106 => "海之家".to_owned(),
        _ => bail!("未知设施编号 {target}"),
    };
    let route = match target % 10 {
        0 => "",
        1 => " 本能路线",
        2 => " 熟练路线",
        _ => bail!("未知设施路线 {target}"),
    };
    let level = target / 10 % 10;
    Ok(format!("{name} Lv{level}{route}（{target}）"))
}

impl ManualTrainer {
    fn read_plan(actions: &[Action]) -> Result<usize> {
        println!("建设计划（共 {} 份）", actions.len());
        let mut prefix = Vec::new();
        loop {
            let choices = plan_choices(actions, &prefix);
            ensure!(!choices.is_empty(), "没有匹配的建设计划");
            if !prefix.is_empty() {
                let selected = prefix.iter().copied().map(target_label).collect::<Result<Vec<_>>>()?;
                println!("已选  {}", selected.join(" → "));
            }
            if let [PlanChoice::Submit(index)] = choices.as_slice() {
                return Ok(*index);
            }
            for (idx, choice) in choices.iter().enumerate() {
                match choice {
                    PlanChoice::Submit(_) => println!("  [{idx}] 提交当前计划"),
                    PlanChoice::Upgrade(target) => println!("  [{idx}] {}", target_label(*target)?),
                }
            }
            let idx = prompt("选择建设编号", |line| parse_index(line, choices.len()))?;
            match choices.get(idx).context("建设选项下标越界")? {
                PlanChoice::Submit(index) => return Ok(*index),
                PlanChoice::Upgrade(target) => prefix.push(*target),
            }
        }
    }

    /// 打印局面摘要（纯文本，无颜色）
    fn show_board(game: &IslandGame) -> Result<String> {
        let consts = &Data::get()?.consts;
        let uma = game.uma();
        let status = uma.five_status.map(display_status);
        let mut out = String::new();
        out.push_str(&format!(
            "回合 {}/{}  阶段 {}\n",
            game.turn() + 1,
            game.max_turn() + 1,
            game.stage().get()
        ));
        let view = game.view();
        if let Some(fans) = view.fans {
            out.push_str(&format!("粉丝 {fans}\n"));
        }
        if let Some(v) = view.construction {
            out.push_str(&format!(
                "发展 Pt {}  预算 {}  已结算 {}  岛训券 {}\n设施 {:?}  计划 {:?}\n",
                v.points, v.budget, v.settled, v.tickets, v.facilities, v.plan
            ));
        }
        out.push_str(&format!(
            "体力 {}/{}  干劲 {}  技能点 {}  五维 速{} 耐{} 力{} 根{} 智{}\n",
            uma.vital,
            uma.max_vital,
            uma.motivation,
            uma.skill_pt,
            status[0],
            status[1],
            status[2],
            status[3],
            status[4]
        ));
        out.push_str("人头:\n");
        for person in game.persons() {
            out.push_str(&format!(
                "  [{}] {} 训练类型={} 牵绊={}\n",
                person.person_index,
                person.short_name(),
                person.train_type,
                person.friendship
            ));
        }
        out.push_str("训练位人数:");
        for train in 0..5 {
            out.push_str(&format!(
                " {}{}",
                consts.train_name(train),
                game.count_training_persons(train)
            ));
        }
        out.push('\n');
        Ok(out)
    }

    fn show_actions(game: &IslandGame, actions: &[Action]) -> Result<()> {
        let mut out = Self::show_board(game)?;
        out.push_str("可选动作:\n");
        for (idx, action) in actions.iter().enumerate() {
            out.push_str(&format!("  [{idx}] {action}"));
            if matches!(action, Action::Train(_) | Action::IslandTrain) {
                let p = match game.training_preview(action) {
                    Ok(preview) => preview,
                    Err(err) => {
                        out.push_str(&format!("  预览不可用（{err:#}）\n"));
                        continue;
                    }
                };
                out.push_str(&format!(
                    "  下层 {:?}  上层 {:?}  体力 {:+}  失败 {}%  发展 +{}  灵感 {:?}{}",
                    p.lower,
                    p.upper,
                    p.vitality,
                    p.failure_rate,
                    p.development,
                    p.hint_candidates,
                    if p.collect_all { " 全领" } else { "" }
                ));
            }
            out.push('\n');
        }
        println!("{out}");
        Ok(())
    }

    /// 打印事件选项组（每组 = 一个可选分支，组内是该分支的可能结果）
    fn show_choices(choices: &[Vec<EventChoice>]) -> String {
        let mut out = String::from("事件选项:\n");
        for (idx, group) in choices.iter().enumerate() {
            out.push_str(&format!("  [{idx}]"));
            if group.is_empty() {
                out.push_str(" （空组）");
            }
            for choice in group {
                out.push_str(&format!("  概率{}% {}", choice.prob, choice.value));
            }
            out.push('\n');
        }
        out
    }
}

impl Trainer<IslandGame> for ManualTrainer {
    fn select_action(&self, game: &IslandGame, actions: &[Action], _rng: &mut StdRng) -> Result<usize> {
        ensure!(!actions.is_empty(), "当前没有可选动作");
        if game.stage() == Stage::Train.into() {
            Self::show_actions(game, actions)?;
            return prompt("选择行动编号", |line| parse_index(line, actions.len()));
        }
        print!("{}", Self::show_board(game)?);
        Self::read_plan(actions)
    }

    fn select_choice(&self, _game: &IslandGame, choices: &[Vec<EventChoice>], _rng: &mut StdRng) -> Result<usize> {
        println!("{}", Self::show_choices(choices));
        prompt("选择事件选项编号", |line| parse_index(line, choices.len()))
    }

    fn select_event_choice(
        &self,
        game: &IslandGame,
        event: &EventData,
        choices: &[Vec<EventChoice>],
        rng: &mut StdRng,
    ) -> Result<usize> {
        println!("事件 #{} {}", event.id, event.name);
        self.select_choice(game, choices, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use island_core::BuildPlan;

    #[test]
    fn plan_menu_preserves_order_early_submission_and_original_indices() -> Result<()> {
        use PlanChoice::{Submit, Upgrade};

        let actions = [
            Action::Plan(BuildPlan::ordered(&[10232, 10131])?),
            Action::Plan(BuildPlan::ordered(&[10131, 10232])?),
            Action::Plan(BuildPlan::ordered(&[10131])?),
            Action::Plan(BuildPlan::ordered(&[10132, 10232])?),
        ];
        assert_eq!(
            plan_choices(&actions, &[]),
            [Upgrade(10131), Upgrade(10132), Upgrade(10232)]
        );
        assert_eq!(plan_choices(&actions, &[10131]), [Submit(2), Upgrade(10232)]);
        assert_eq!(plan_choices(&actions, &[10131, 10232]), [Submit(1)]);
        assert_eq!(plan_choices(&actions, &[10232, 10131]), [Submit(0)]);
        assert_eq!(plan_choices(&actions, &[10132, 10232]), [Submit(3)]);
        assert!(plan_choices(&actions, &[10132, 10131]).is_empty());
        Ok(())
    }

    #[test]
    fn only_display_halves_the_excess() {
        let actual = [1191, 1200, 1201, 1202, 1214].map(display_status);
        assert_eq!(actual, [1191, 1200, 1200, 1201, 1207]);
    }
}

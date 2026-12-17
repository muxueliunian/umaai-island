//! 手动核对。计划和行动按编号选择，通用事件按当前阶段逐行输入。

mod experiment;
mod race;

pub(super) use experiment::{experiment, race_check};

use std::collections::BTreeSet;
use std::io::{self, IsTerminal, Write};

use anyhow::{Context, Result, bail, ensure};
use island_core::{Action, CareerFailure, IslandGame, KnownEvents, Stage, TuckerRepeat};
use rand::SeedableRng;
use rand::rngs::StdRng;
use umaai_core::Data;
use umaai_core::gamedata::{EventChoice, EventData};
use umasim::game::{Game, Trainer};

/// 手动模式的逐阶段输入示例。
pub(super) const EVENT_HELP: &str = r#"每次 Begin 和 End 各输入一行 JSON。仅在确认没有其他剧情时填写空数组。
T1 仅角色登场    {"phase":"begin","fixed":{"kind":"debut"},"events":[]}
普通回合无事件   {"phase":"begin","events":[]}
行动后无需补录   {"phase":"end","events":[]}
休息回复 50 的记录   {"phase":"end","outcome":{"kind":"rest","effects":{"stats":[0,0,0,0,0,0],"limits":[0,0,0,0,0],"vital":50,"max_vital":0,"motivation":0,"bonds":[],"hints":[]}},"events":[]}
新年、继承需填写 fixed，休息、普通外出、重伤和比赛需填写 outcome。
塔克实录在该阶段 JSON 前单独输入。Begin 用 unlock=hit 或 unlock=miss，End 用 repeat=miss、steady、raised 或 capped。
中山庆典实际参训时，在行动菜单用 failure=训练格,失败率 记录面板值，例如 failure=0,0。训练格从 0 开始。
Train 按编号选行动。可先单独输入 fans=赛前粉丝数 或 filter=最低适性（1 至 8 对应 G 至 S），再选编号。
已核实本回合可报清单时，先输入 entries=298,946 这样的编号列表，确认无可报赛事时输入 entries=none。
目标分支日按提示输入真实 program_id，无目标输入 none。粉丝不足且确认未报名时输入 missed。
选中自选赛后输入实际可报的 program_id 和赛前粉丝数，以空格分隔。已有粉丝数时可省略第二项。
End 的特殊限期先输入 goal=met 或 goal=failed。非比赛日可先输入 fans=回合末粉丝数，再输入 JSON。
比赛用最终名次和含首笔奖励的粉丝总数。目标赛及 URA 的 goal 填 met 或 failed，自选赛填 not_required。
T12 出道赛示例（台服 102902，六张支援卡）。请使用当前角色的实际编号与赛果。
{"phase":"end","outcome":{"kind":"race","result":{"program_id":1090,"rank":1,"fans":1151,"effects":{"stats":[0,0,3,3,3,39],"limits":[0,0,0,0,0],"vital":0,"max_vital":0,"motivation":0,"bonds":[[6,4]],"hints":[]},"development":60,"goal":"met"}},"events":[]}
五维正增量填折半前数值，负增量和上限填原值。干劲、牵绊填净变化。卡槽从 0 开始，事件选择从 1 开始。"#;

fn parse_events(line: &str) -> Result<KnownEvents> {
    ensure!(!line.trim().is_empty(), "空行不能确认本阶段的事件结果");
    serde_json::from_str(line).context("事件 JSON 无效")
}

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

fn repeat_observation(value: &str) -> Result<TuckerRepeat> {
    match value {
        "miss" => Ok(TuckerRepeat::Miss),
        "steady" => Ok(TuckerRepeat::Steady),
        "raised" => Ok(TuckerRepeat::Raised),
        "capped" => Ok(TuckerRepeat::Capped),
        _ => bail!("重复事件结果须为 miss、steady、raised 或 capped"),
    }
}

fn read_events(game: &mut IslandGame, stage: Stage) -> Result<()> {
    let day = u8::try_from(game.turn() + 1)?;
    let label = format!("T{day} {stage:?} 事件 JSON");
    loop {
        let settled = prompt(&label, |line| {
            if let Some(value) = line.strip_prefix("unlock=") {
                ensure!(matches!(value, "hit" | "miss"), "塔克解锁结果须为 hit 或 miss");
                game.set_observed_tucker_unlock(day, value == "hit")?;
                return Ok(false);
            }
            if let Some(value) = line.strip_prefix("repeat=") {
                game.set_observed_tucker_repeat(day, repeat_observation(value)?)?;
                return Ok(false);
            }
            if stage == Stage::End && race::update_end(game, day, line)? {
                return Ok(false);
            }
            game.settle_events(day, parse_events(line)?)?;
            Ok(true)
        })?;
        if settled {
            return Ok(());
        }
    }
}

/// 只在当前阶段结算成功后推进，沿用引擎的种子和终局钩子。
pub(super) fn run(mut game: IslandGame, seed: u64) -> Result<()> {
    println!("{EVENT_HELP}");
    game.set_rule_master(seed);
    let mut decision = StdRng::seed_from_u64(seed);
    loop {
        if game.stage() == Stage::Begin.into() {
            read_events(&mut game, Stage::Begin)?;
        } else if game.stage() == Stage::End.into() {
            read_events(&mut game, Stage::End)?;
        } else if game.stage() == Stage::Train.into() {
            race::train(&mut game, &mut decision)?;
        } else {
            game.run_stage(&ManualTrainer, &mut decision)?;
        }
        if !game.next() {
            break;
        }
    }
    if let Some(failure) = game.career_failure() {
        let reason = match failure {
            CareerFailure::Target => "比赛名次未达标",
            CareerFailure::NotEntered => "未能报名目标赛",
            CareerFailure::Fans => "限期粉丝数不足",
            CareerFailure::Placements => "限期内达标场次不足",
            CareerFailure::Special => "特殊限期目标未达成",
        };
        println!("T{} 育成结束，{reason}", game.turn() + 1);
        return Ok(());
    }
    game.on_simulation_end(&ManualTrainer, &mut decision)?;
    let uma = game.uma();
    let score = uma.calc_score()?;
    let rank = Data::get()?.consts.get_rank_name(score);
    println!(
        "终局评分 {score}（{rank}）  技能 Pt {}  五维原值 {:?}",
        uma.skill_pt, uma.five_status
    );
    Ok(())
}

fn parse_index(line: &str, len: usize) -> Result<usize> {
    let index = line.parse::<usize>().context("请输入行动或选项编号")?;
    ensure!(index < len, "请输入 0..{} 之间的编号", len.saturating_sub(1));
    Ok(index)
}

struct ManualTrainer;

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
    fn explicit_phase_records_accept_empty_event_lists() -> Result<()> {
        let debut = parse_events(r#"{"phase":"begin","fixed":{"kind":"debut"},"events":[]}"#)?;
        assert!(matches!(debut, KnownEvents::Begin { fixed: Some(_), .. }));
        let end = parse_events(r#"{"phase":"end","events":[]}"#)?;
        assert!(matches!(end, KnownEvents::End { outcome: None, events } if events.is_empty()));
        Ok(())
    }

    #[test]
    fn all_manual_examples_are_complete_records() -> Result<()> {
        let mut count = 0;
        for line in EVENT_HELP.lines() {
            if let Some(start) = line.find('{') {
                parse_events(&line[start..])?;
                count += 1;
            }
        }
        assert_eq!(count, 5);
        Ok(())
    }

    #[test]
    fn debut_example_uses_the_taiwan_receipt() -> Result<()> {
        use island_core::{ActionOutcome, RaceGoal, testing};

        let line = EVENT_HELP
            .lines()
            .find(|line| line.contains(r#""kind":"race""#))
            .context("缺少出道赛示例")?;
        let KnownEvents::End {
            outcome: Some(ActionOutcome::Race { result }),
            events,
        } = parse_events(line)?
        else {
            bail!("出道赛示例需要 End 赛果");
        };
        let path = testing::repo_root().join("tests/fixtures/race_results.json");
        let receipts: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let debut = &receipts["taiwan"][0];
        assert_eq!(debut["day"], 12);
        assert_eq!(debut["program_id"], result.program_id);
        assert_eq!(debut["rank"], result.rank);
        assert_eq!(debut["fans_after"], result.fans);
        assert_eq!(debut["gain"], serde_json::to_value(result.effects.stats)?);
        assert_eq!(debut["development"], result.development);
        assert_eq!(result.effects.bonds, [(6, 4)]);
        assert_eq!(result.goal, RaceGoal::Met);
        assert!(events.is_empty());
        Ok(())
    }

    #[test]
    fn missing_or_ambiguous_events_are_rejected() {
        assert_eq!(repeat_observation("capped").ok(), Some(TuckerRepeat::Capped));
        assert!(repeat_observation("unknown").is_err());
        for line in [
            "",
            "  ",
            r#"{"phase":"begin"}"#,
            r#"{"events":[]}"#,
            r#"{"phase":"end","events":null}"#,
            r#"{"phase":"end","events":[]} {"phase":"begin","events":[]}"#,
        ] {
            assert!(parse_events(line).is_err(), "{line}");
        }
    }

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

//! 手动模式只采集当前面板的报名与限期信息，实际赛果在 End 结算。

use anyhow::{Context, Result, bail, ensure};
use island_core::{Action, IslandGame};
use rand::rngs::StdRng;
use umasim::game::Game;
use umasim::search::FlatSearchGame;

use super::{ManualTrainer, parse_index, prompt};

fn fans(value: &str) -> Result<u32> {
    value.parse().context("粉丝数须为非负整数")
}

fn special_goal(value: &str) -> Result<bool> {
    match value {
        "met" => Ok(true),
        "failed" => Ok(false),
        _ => bail!("特殊限期请输入 goal=met 或 goal=failed"),
    }
}

/// 只登记当前 End 的附加信息。返回 true 时继续等本阶段的 JSON。
pub(super) fn update_end(game: &mut IslandGame, day: u8, line: &str) -> Result<bool> {
    if let Some(value) = line.strip_prefix("fans=") {
        game.set_end_fan_count(day, fans(value)?)?;
    } else if let Some(value) = line.strip_prefix("goal=") {
        game.set_special_goal(day, special_goal(value)?)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

fn program_id(value: &str) -> Result<u32> {
    let id = value.parse().context("program_id 须为正整数")?;
    ensure!(id > 0, "program_id 不能为零");
    Ok(id)
}

fn branch(line: &str) -> Result<Option<u32>> {
    match line {
        "none" => Ok(None),
        id => Ok(Some(program_id(id)?)),
    }
}

fn target_minimum(game: &mut IslandGame, day: u8) -> Result<u32> {
    let choices = game.target_branches()?;
    if !choices.is_empty() {
        let label = format!("T{day} 目标分支 {choices:?}，输入实际 program_id 或 none");
        prompt(&label, |line| game.set_target_branch(day, branch(line)?))?;
    }
    let targets = game.target_programs()?;
    if targets.is_empty() {
        return Ok(0);
    }
    let mut ids = Vec::new();
    let mut minimum = u32::MAX;
    for (id, _) in targets {
        minimum = minimum.min(game.program(id)?.need_fans);
        ids.push(id);
    }
    println!("T{day} 目标赛 program_id {ids:?}，最低粉丝数 {minimum}");
    Ok(minimum)
}

fn entries(value: &str) -> Result<Vec<u32>> {
    if value == "none" {
        return Ok(Vec::new());
    }
    value.split(',').map(|id| program_id(id.trim())).collect()
}

fn entry(line: &str, known: Option<u32>) -> Result<(u32, u32)> {
    let mut fields = line.split_whitespace();
    let id = program_id(fields.next().context("缺少实际可报的 program_id")?)?;
    let total = fields
        .next()
        .map(fans)
        .transpose()?
        .or(known)
        .context("缺少赛前粉丝数")?;
    ensure!(fields.next().is_none(), "只填一个 program_id 和赛前粉丝数");
    Ok((id, total))
}

fn enter_optional(game: &mut IslandGame, decision: &mut StdRng, day: u8) -> Result<bool> {
    let ids: Vec<_> = game.optional_races()?.iter().map(|race| race.id).collect();
    println!("T{day} 日历候选 {ids:?}，请按实际可报清单填写。");
    let label = format!("T{day} 自选赛 program_id 赛前粉丝数（back 返回行动）");
    prompt(&label, |line| {
        if line == "back" {
            return Ok(false);
        }
        let (id, count) = entry(line, game.view().fans)?;
        let mut next = game.clone();
        next.set_fan_count(day, count)?;
        ensure!(
            next.optional_races()?.iter().any(|race| race.id == id),
            "比赛 {id} 不在当前候选中，请核对可报清单、粉丝、适性和限期"
        );
        // 先查本回合的实际可报范围，再把赛果限定为本次选择的一场。
        next.set_race_entries(day, &[id])?;
        next.apply_root_action(&Action::Race, decision)?;
        *game = next;
        Ok(true)
    })
}

enum Selection {
    Refresh,
    Race,
    Applied,
}

/// 分支和报名只处理当前 Train。补录信息后重建候选，行动成功后才交给下一阶段。
pub(super) fn train(game: &mut IslandGame, decision: &mut StdRng) -> Result<()> {
    let day = u8::try_from(game.turn() + 1)?;
    let minimum = target_minimum(game, day)?;
    loop {
        if minimum > 0 && game.view().fans.is_none_or(|n| n < minimum) {
            let label = format!("T{day} 目标赛至少需 {minimum} 粉丝，输入 fans=总数，确认未报名输入 missed");
            prompt(&label, |line| {
                if line == "missed" {
                    return game.record_missed_target(day);
                }
                let value = line.strip_prefix("fans=").context("请输入 fans=赛前粉丝数")?;
                game.set_fan_count(day, fans(value)?)
            })?;
            if game.career_failure().is_some() {
                return Ok(());
            }
            continue;
        }
        let actions = game.list_actions()?;
        ManualTrainer::show_actions(game, &actions)?;
        let choice = prompt(&format!("T{day} 选择动作编号"), |line| {
            if let Some(value) = line.strip_prefix("fans=") {
                game.set_fan_count(day, fans(value)?)?;
                return Ok(Selection::Refresh);
            }
            if let Some(value) = line.strip_prefix("failure=") {
                let (train, rate) = value.split_once(',').context("请填写训练格,失败率")?;
                game.set_observed_failure_rate(day, train.trim().parse()?, rate.trim().parse()?)?;
                return Ok(Selection::Refresh);
            }
            if let Some(value) = line.strip_prefix("filter=") {
                game.set_race_filter(day, value.parse().context("最低适性须为 1 至 8")?)?;
                return Ok(Selection::Refresh);
            }
            if let Some(value) = line.strip_prefix("entries=") {
                game.set_race_entries(day, &entries(value)?)?;
                return Ok(Selection::Refresh);
            }
            let index = parse_index(line, actions.len())?;
            let action = actions.get(index).context("行动下标越界")?;
            if *action == Action::Race {
                return Ok(Selection::Race);
            }
            let mut next = game.clone();
            next.apply_root_action(action, decision)?;
            *game = next;
            Ok(Selection::Applied)
        })?;
        match choice {
            Selection::Applied => return Ok(()),
            Selection::Race if enter_optional(game, decision, day)? => return Ok(()),
            Selection::Refresh | Selection::Race => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_and_special_goal_require_explicit_values() -> Result<()> {
        assert_eq!(branch("168")?, Some(168));
        assert_eq!(branch("none")?, None);
        assert!(special_goal("met")?);
        assert!(!special_goal("failed")?);
        for value in ["", "0", "-1", "unknown"] {
            assert!(branch(value).is_err());
            assert!(special_goal(value).is_err());
        }
        Ok(())
    }

    #[test]
    fn offered_programs_require_ids_or_an_explicit_empty_list() -> Result<()> {
        assert_eq!(entries("298,946")?, [298, 946]);
        assert_eq!(entries("633")?, [633]);
        assert!(entries("none")?.is_empty());
        for line in ["", ",", "0", "298,", "298,,946", "none,946", "298 946"] {
            assert!(entries(line).is_err(), "{line}");
        }
        Ok(())
    }

    #[test]
    fn entry_requires_a_program_and_an_actual_fan_total() -> Result<()> {
        assert_eq!(entry("633 1447", None)?, (633, 1447));
        assert_eq!(entry("633", Some(1447))?, (633, 1447));
        assert_eq!(entry("633 1447", Some(350))?, (633, 1447));
        assert!(entry("633", None).is_err());
        for line in ["", "0 1447", "633 -1", "633 1447 1", "633 4294967296"] {
            assert!(entry(line, Some(350)).is_err());
        }
        Ok(())
    }
}

//! 台服预览优先。没有预览时先查本地事件，再核对 URA 数值。

mod local;
mod ura;

use anyhow::{Context, Result, ensure};
use umaai::protocol::StoryStatus;
use umaai_core::gamedata::ActionValue;
use umasim::game::{Game, PersonType};

use super::rewards::{Effect, Gain};
use super::{EventInput, IslandGame, Stage};

impl EventInput {
    pub(super) fn effects(
        &self,
        game: &IslandGame,
        story: Option<&StoryStatus>,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<Vec<Effect>>> {
        if self.story_id == 400011023 {
            warnings.push("灵感按新增等级估值，未区分技能用途".into());
        }
        let tucker = matches!(self.story_id, 809049004 | 809049013 | 400011111);
        if tucker {
            ensure!(
                matches!(self.choice_numbers.as_slice(), [1, 2] | [2, 1]),
                "塔克选项编号不符"
            );
            ensure!(
                (self.story_id == 809049004) == (game.stage == Stage::Train),
                "塔克剧情与当日行动时序不符"
            );
            if self.story_id != 400011111 {
                ensure!(game.friend.card_id == Some(self.support_card_id), "塔克卡片与编组不符");
            }
            ensure!(
                self.last_command_id.is_none_or(|id| id == 390),
                "塔克剧情与本日外出指令冲突"
            );
            if self.story_id == 809049013 {
                warnings.push("塔克第三段外出按实际等级结算，后续追加事件沿用基策".into());
            }
        }
        if let Some(rows) = &self.choice_reward_array {
            if self.story_id != 809049013 {
                let mut groups = self
                    .choice_numbers
                    .iter()
                    .map(|&n| self.preview(game, rows, n))
                    .collect::<Result<Vec<_>>>()?;
                if groups.iter().any(|g| Effect::needs_weights(g))
                    && let Ok(reference) = self.fallback(game, story, &mut Vec::new())
                {
                    let mut estimated = false;
                    for (actual, model) in groups.iter_mut().zip(reference) {
                        estimated |= Effect::match_weights(actual, &model);
                    }
                    if estimated {
                        estimated_warning(warnings)?;
                    }
                }
                return Ok(groups);
            }
            for &number in &self.choice_numbers {
                let mut matching = rows.iter().filter(|row| row.select_index == number);
                let row = matching
                    .next()
                    .with_context(|| format!("选项 {number} 缺少第三段外出预览"))?;
                ensure!(matching.next().is_none(), "选项 {number} 的第三段外出预览重复");
                row.check_third_outing(game)?;
            }
        }
        if tucker {
            return Ok(self
                .choice_numbers
                .iter()
                .map(|&n| vec![Effect::tucker(self.story_id, n)])
                .collect());
        }
        let groups = self.fallback(game, story, warnings)?;
        if groups
            .iter()
            .any(|rows| rows.len() > 1 && rows.iter().all(|r| r.weight().is_some()))
        {
            estimated_warning(warnings)?;
        }
        Ok(groups)
    }

    fn fallback(
        &self,
        game: &IslandGame,
        story: Option<&StoryStatus>,
        warnings: &mut Vec<String>,
    ) -> Result<Vec<Vec<Effect>>> {
        if self.event_id == 7017 {
            ensure!(
                game.stage == Stage::End && self.choice_numbers.len() == 2,
                "加练时点或选项数量不符"
            );
            return self
                .choice_numbers
                .iter()
                .map(|&n| self.extra_training(game, n))
                .collect();
        }
        if let Some(groups) = self.local_choices(game)? {
            warnings.push("暂无台服奖励预览，按本地事件表估值".into());
            return Ok(groups);
        }
        let story = story.context("缺少台服选项预览和 URA 效果表")?;
        ensure!(self.matches_story(story), "URA 选项组与真实按钮不符");
        warnings.push("暂无台服奖励预览，按 URA 事件表估值".into());
        self.choice_numbers
            .iter()
            .map(|&number| {
                let index = usize::try_from(number.checked_sub(1).context("按钮编号应为正数")?)?;
                let group = story.choices.get(index).context("按钮与 URA 选项无法对应")?;
                let mut rows = Vec::new();
                for choice in group {
                    ensure!(
                        choice.success_effect_value.is_some() || choice.failed_effect_value.is_some(),
                        "URA 选项 {number} 有无法数值化的结果"
                    );
                    for (text, value) in [
                        (&choice.success_effect, &choice.success_effect_value),
                        (&choice.failed_effect, &choice.failed_effect_value),
                    ] {
                        let Some(effect) = value else {
                            ensure!(text.trim().is_empty(), "URA 选项 {number} 有效果描述但缺少数值");
                            continue;
                        };
                        let gain = self.story_gain(game, number, text, effect)?;
                        if !rows.contains(&gain) {
                            rows.push(gain);
                        }
                    }
                }
                ensure!(!rows.is_empty(), "URA 选项 {number} 缺少确定收益");
                if group.len() == 1 && rows.len() == 2 {
                    let mut pair = rows.into_iter();
                    let success = pair.next().context("缺少成功分支")?;
                    let failure = pair.next().context("缺少失败分支")?;
                    return Effect::success_failure(self.story_id, success, failure);
                }
                Ok(rows
                    .into_iter()
                    .map(|gain| Effect::general(self.story_id, gain))
                    .collect())
            })
            .collect()
    }

    fn extra_training(&self, game: &IslandGame, number: u32) -> Result<Vec<Effect>> {
        ensure!(matches!(number, 1 | 2), "未知加练选项");
        let value = ActionValue {
            vital: if number == 2 { 5 } else { -5 },
            ..Default::default()
        };
        let mut gain = Gain::from_value(value, None, &[])?;
        if number == 2 {
            return Ok(vec![Effect::general(self.story_id, gain)]);
        }
        let slot = game.person_index_of_type(PersonType::Yayoi).context("缺少理事长")?;
        gain.observed_bond(game, slot, 5)?;
        gain.training_gain(self.last_command_id, game.day()?, 5)?;
        let mut cured = gain.clone();
        cured.cure(game, 1)?;
        Effect::success_failure(self.story_id, cured, gain)
    }
}

fn estimated_warning(warnings: &mut Vec<String>) -> Result<()> {
    let rate = Effect::default_success_percent()?;
    warnings.push(format!("未提供分支概率，按默认成功率 {rate}% 估算"));
    Ok(())
}

//! URA 资料只在没有台服预览时使用。无法确认数值的选项不按空奖励处理。

use anyhow::{Context, Result, ensure};
use umaai::protocol::{StoryEffectValue, StoryStatus};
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
            ensure!(self.choice_numbers.len() == 2, "塔克选项数量不符");
            ensure!(
                (self.story_id == 809049004) == (game.stage == Stage::Train),
                "塔克剧情与当日行动时序不符"
            );
            if self.story_id != 400011111 {
                ensure!(game.friend.card_id == Some(self.support_card_id), "塔克卡片与编组不符");
            }
            if self.story_id == 809049013 {
                warnings.push("塔克第三段外出按实际等级结算，后续追加事件沿用基策".into());
            }
        }
        if let Some(rows) = &self.choice_reward_array {
            if self.story_id != 809049013 {
                return self
                    .choice_numbers
                    .iter()
                    .map(|&n| self.preview(game, rows, n))
                    .collect();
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
                        let gain = self.story_gain(game, effect, number)?;
                        if !rows.contains(&gain) {
                            rows.push(gain);
                        }
                    }
                }
                ensure!(!rows.is_empty(), "URA 选项 {number} 缺少确定收益");
                Ok(rows
                    .into_iter()
                    .map(|gain| Effect::general(self.story_id, gain))
                    .collect())
            })
            .collect()
    }

    fn story_gain(&self, game: &IslandGame, effect: &StoryEffectValue, number: u32) -> Result<Gain> {
        ensure!(
            effect.extras.is_empty() && effect.buff_name.as_deref().is_none_or(str::is_empty),
            "URA 事件含未核实的特殊效果，等待台服预览"
        );
        ensure!(
            effect.values.len() == 10 && effect.values.iter().all(|v| (-1000..=1000).contains(v)),
            "URA 事件数值槽位无效"
        );
        let mut gain = Gain::default();
        let value = &mut gain.row.value;
        value.status_pt = effect.status_pt()?;
        value.vital = effect.vital()?;
        value.motivation = effect.motivation()?;
        value.hint_level = effect.hint_level()?;
        value.friendship = effect.friendship()?;
        if value.friendship != 0 {
            gain.target = Some(
                game.person_index_of_card(self.support_card_id)
                    .context("URA 事件牵绊归属不明")?,
            );
        }
        // 台服实录核对的两次新年数值高于旧 URA 表，属性方向仍由本人剧情决定。
        match (self.story_id, number) {
            (501029101, 1) => value.status_pt = [0, 0, 0, 25, 0, 0],
            (501029102, 2) => value.status_pt = [8, 8, 8, 8, 8, 0],
            _ => {}
        }
        ensure!(*value != Default::default(), "URA 事件仅有占位效果");
        Ok(gain)
    }

    fn extra_training(&self, game: &IslandGame, number: u32) -> Result<Vec<Effect>> {
        let mut gain = Gain::default();
        if number == 2 {
            gain.row.value.vital = 5;
            return Ok(vec![Effect::general(self.story_id, gain)]);
        }
        ensure!(number == 1, "未知加练选项");
        gain.row.value.vital = -5;
        let slot = game.person_index_of_type(PersonType::Yayoi).context("缺少理事长")?;
        gain.observed_bond(game, slot, 5)?;
        gain.training_gain(self.last_command_id, game.day()?, 5)?;
        let mut cured = gain.clone();
        cured.cure(game, 1)?;
        let mut rows = Vec::new();
        if cured != gain {
            rows.push(Effect::general(self.story_id, cured));
        }
        rows.push(Effect::general(self.story_id, gain));
        Ok(rows)
    }
}

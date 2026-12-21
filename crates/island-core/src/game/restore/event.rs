//! 线上事件在原按钮顺序下比较。行动前接上当日 Train，行动后只结算未领取的建设节点。

mod rewards;
mod story;
#[cfg(test)]
mod tests;

use anyhow::{Result, bail, ensure};
use rand::seq::IndexedRandom;
use serde::Deserialize;
use umaai::protocol::StoryStatus;
use umaai_core::rng::{EventRng, decision_seed};
use umasim::game::Game;

use crate::{IslandGame, Stage};
use rewards::RewardRow;
pub(crate) use rewards::{Effect, Preview};
pub use rewards::{EventGain, EventOutcome};

/// 插件实际观察到的待选事件。按钮编号与显示位置分开保留。
#[derive(Clone, Debug, Deserialize)]
pub struct EventInput {
    /// 请求奖励预览和提交选择使用的事件编号。
    pub event_id: u32,
    /// 当前剧情编号。
    pub story_id: u32,
    choice_numbers: Vec<u32>,
    support_card_id: u32,
    play_timing: u32,
    last_command_id: Option<u16>,
    remaining_events: usize,
    choice_reward_array: Option<Vec<RewardRow>>,
    // 只由当前局面的 skill_array 注入，不能由奖励段声明已学状态。
    #[serde(skip)]
    learned: Vec<u32>,
}

/// 与待选事件同时观察到的通用信息。
pub struct EventSource<'a> {
    /// URA 资料中的事件，台服实测奖励优先。
    pub story: Option<&'a StoryStatus>,
    /// 训练、比赛、外出等当日行动是否已经提交。
    pub after_action: bool,
}

impl EventInput {
    /// 绑定本次选择前已学的技能编号。直接习得技能时据此排除重复奖励和已学上位技能。
    #[must_use]
    pub fn with_learned_skills(mut self, ids: impl IntoIterator<Item = u32>) -> Self {
        self.learned = ids.into_iter().collect();
        self
    }

    /// 按实际显示顺序返回按钮编号和匹配的首条非空原文。缺失原文不改变按钮顺序。
    pub fn buttons<'a>(&'a self, story: Option<&'a StoryStatus>) -> impl Iterator<Item = (u32, Option<&'a str>)> {
        let matching = story.filter(|s| self.matches_story(s));
        self.choice_numbers.iter().map(move |&number| {
            let text = matching.and_then(|s| {
                let index = usize::try_from(number).ok()?.checked_sub(1)?;
                let group = s.choices.get(index)?;
                group.iter().map(|row| row.option.trim()).find(|s| !s.is_empty())
            });
            (number, text)
        })
    }

    fn matches_story(&self, story: &StoryStatus) -> bool {
        story.id == self.story_id
            && self
                .choice_numbers
                .iter()
                .all(|&n| (1..=story.choices.len()).contains(&(n as usize)))
    }

    /// 当前帧是否携带台服实际奖励预览。
    pub fn has_preview(&self) -> bool {
        self.choice_reward_array.is_some()
    }

    fn validate(&self, source: &EventSource<'_>) -> Result<()> {
        ensure!(self.event_id > 0 && self.story_id > 0, "事件或剧情编号无效");
        ensure!(self.choice_numbers.len() > 1, "没有多个待选按钮");
        for (index, number) in self.choice_numbers.iter().enumerate() {
            ensure!(
                *number > 0 && !self.choice_numbers[..index].contains(number),
                "按钮编号无效或重复"
            );
        }
        ensure!(
            source.story.is_none_or(|s| s.id == self.story_id),
            "URA 事件与当前剧情不符"
        );
        ensure!(
            source.after_action || self.last_command_id.is_none(),
            "行动前出现本日行动编号"
        );
        if let Some(rows) = &self.choice_reward_array {
            ensure!(
                rows.iter().all(|r| self.choice_numbers.contains(&r.select_index)),
                "奖励预览含未知按钮"
            );
        }
        Ok(())
    }

    pub(crate) fn groups(
        &self,
        game: &IslandGame,
        source: EventSource<'_>,
        warnings: &mut Vec<String>,
    ) -> Result<(Vec<Vec<Effect>>, bool)> {
        self.validate(&source)?;
        let groups = self.effects(game, source.story, warnings)?;
        let mut searchable = true;
        if self.remaining_events > 0 {
            warnings.push("同一队列仍有待处理事件，按当前选项基策估值".into());
            searchable = false;
        }
        if !matches!((game.stage, self.play_timing), (Stage::Train, 1) | (Stage::End, 6 | 10))
            || (game.stage == Stage::End && game.day()? == 78)
        {
            warnings.push("事件后的阶段尚未核实，按基策估值".into());
            searchable = false;
        }
        Ok((groups, searchable))
    }
}

impl Effect {
    pub(crate) fn branch(base: &IslandGame, rows: &[Self], seed: u64) -> Result<IslandGame> {
        let mut game = base.rollout_branch(seed);
        // 决策面 2 的按钮共享局部流。结果抽签和随机属性不推进同日后续阶段的事件流。
        let mut rng = EventRng::new(decision_seed(seed, game.turn().try_into()?, 2, 0));
        let row = match rows {
            [] => bail!("缺少选项结果"),
            [only] => only,
            _ => rows.choose_weighted(&mut rng, |r| r.weight().unwrap_or_default())?,
        };
        row.apply(&mut game, &mut rng)?;
        game.with_rule_streams(|game, streams| game.finish_online_event(&mut streams.event))?;
        game.refresh_event_commands(base)?;
        Ok(game)
    }
}

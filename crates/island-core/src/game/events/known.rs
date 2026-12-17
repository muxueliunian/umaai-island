//! 通用事件只接收当前阶段已知的结果。缺记录与明确无事件是两种不同状态。

use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU8, NonZeroU32};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use super::effects::EventTarget;
use super::{AfterAction, EventEffects, EventProgress, IslandGame};
use crate::game::racing::Races;
use crate::game::{Aptitudes, RaceGoal, Stage};

#[cfg(test)]
mod rejection;
#[cfg(test)]
mod tests;

/// 固定时点的实结。两次继承不能用事件表里的空白奖励代替。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FixedEvent {
    /// T1 角色登场，发放一次 120 技能 Pt。
    #[serde(deserialize_with = "no_details")]
    Debut,
    /// T25 或 T49 的育成马新年事件。选项从 1 开始，奖励使用本次实际结果。
    NewYear {
        /// 选中的选项，范围 1 至 3。
        choice: u8,
        /// 角色本次奖励，不含塔克的新年事件。
        effects: EventEffects,
    },
    /// T31 或 T55 的继承实结。
    Inheritance {
        /// 五维、上限、灵感等独立增量。
        effects: EventEffects,
        /// 继承后的实际适性。未改变时可省略。
        aptitudes: Option<Aptitudes>,
    },
}

/// 一个选项的实际选择。两项均按游戏中的 1 起算。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventChoice {
    /// 选择的序号。
    pub selected: NonZeroU8,
    /// 本次显示的选项数。
    pub total: NonZeroU8,
}

/// 普通剧情来源。卡槽使用局内下标，从 0 开始，卡号不含突破档。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EventSource {
    /// 育成马的普通剧情。
    #[serde(deserialize_with = "no_details")]
    Uma,
    /// 单次支援事件，包括塔克独立的选择事件。
    Support {
        /// 实际卡槽。
        slot: usize,
        /// 支援卡编号。
        card: u32,
    },
    /// 同一卡槽按序触发的连续事件。
    Chain {
        /// 实际卡槽。
        slot: usize,
        /// 支援卡编号。
        card: u32,
        /// 同一条连续事件的共同标识。
        series: NonZeroU32,
        /// 从第一段开始，不得跳段。
        step: NonZeroU8,
    },
    /// 卡组外的支援剧情，不能给编组内的卡增加牵绊。
    Guest {
        /// 卡组外支援卡编号。
        card: u32,
    },
    /// 育成马的固有技能实际升档。
    UniqueLevel {
        /// 技能编号。
        skill: NonZeroU32,
        /// 已知的升级前等级。
        before: NonZeroU8,
        /// 已知的升级后等级。
        after: NonZeroU8,
    },
    /// 成功训练后的追加训练。
    #[serde(deserialize_with = "no_details")]
    ExtraTraining,
    /// 干劲下降事件，含被正向思考抵消的实结。
    #[serde(deserialize_with = "no_details")]
    MoodLoss,
    /// 理事长或记者参加训练后的额外事件，由剧情编号确定实际人员。
    #[serde(deserialize_with = "no_details")]
    Staff,
    /// 赛后的记者事件。
    #[serde(deserialize_with = "no_details")]
    Reporter,
    /// 剧本和塔克结局后的育成马事件。
    #[serde(deserialize_with = "no_details")]
    Ending,
}

/// 已经确认发生的一笔剧情。未命中的事件不放进列表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownEvent {
    /// 真实剧情编号。同一阶段内不得重复提交同一来源的同一剧情。
    pub story: u32,
    /// 奖励的来源与类型。
    pub source: EventSource,
    /// 本次可选时必填，无选项时省略。
    pub choice: Option<EventChoice>,
    /// 已知的同一来源、同一剧情全局次数上限。
    pub max_times: Option<NonZeroU8>,
    /// 同一阶段内至多触发一次的互斥组。
    pub exclusive_group: Option<NonZeroU32>,
    /// 已经分辨具体分支的奖励。
    pub effects: EventEffects,
}

/// 已确认的最终赛果。缺少任一字段时不计算胜率或代填奖励。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RaceResult {
    /// 实际参加的 single_mode_program.id。不能用当日最高可报等级替代。
    pub program_id: u32,
    /// 最终名次，从 1 开始。
    pub rank: u16,
    /// 包含赛后首笔事件的最终粉丝数。
    pub fans: u32,
    /// 赛后首笔奖励，已经应用赛后加成。五维正数填折半前增量。
    pub effects: EventEffects,
    /// 赛后实际获得的发展 Pt。建设阶段结束后为 0。
    pub development: u16,
    /// 官方目标的实结状态。
    pub goal: RaceGoal,
}

/// 需要额外实录的行动结果。普通训练失败的轻重伤仍按行动前失败率区分。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionOutcome {
    /// 实际赛果，包含本次比赛的首笔奖励与粉丝总数。
    Race {
        /// 只接受本回合的最终名次。
        result: RaceResult,
    },
    /// 休息的实际体力与状态变化。
    Rest {
        /// 直接结算，不再随机抽取休息档位。
        effects: EventEffects,
    },
    /// 普通外出的实际变化。
    Outing {
        /// 已选分支的结果。
        effects: EventEffects,
    },
    /// 重伤额外损失的两项五维下标。两者不同，允许其中一项与训练属性重合。
    SevereInjury {
        /// 速、耐、力、根、智分别为 0 至 4。
        extra: [u8; 2],
    },
}

/// 当前阶段已经查明的全部通用事件，按实际发生顺序提供。空数组明确表示没有其他事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub enum KnownEvents {
    /// 生成训练面板之前。T25 的角色新年在塔克新年之前。
    Begin {
        /// 固定回合必须提供对应事件，其余回合省略。
        fixed: Option<FixedEvent>,
        /// 固定事件和塔克判定后的普通剧情。
        events: Vec<KnownEvent>,
    },
    /// 行动结束后。记者在比赛奖励后、剧本结局前，角色结局在塔克结局后。
    End {
        /// 仅在行动本身仍需要实录时提供。
        outcome: Option<ActionOutcome>,
        /// 已经确认的后续剧情。
        events: Vec<KnownEvent>,
    },
}

impl EventProgress {
    fn open_unique(&mut self, skill: u32, level: u8) -> Result<()> {
        ensure!(self.unique.is_none(), "开局固有已初始化");
        self.unique = Some((
            NonZeroU32::new(skill).context("缺少开局固有技能")?,
            NonZeroU8::new(level).context("缺少开局固有等级")?,
        ));
        Ok(())
    }

    fn observed_unique(&self) -> Option<(u32, u8)> {
        self.unique.map(|(skill, level)| (skill.get(), level.get()))
    }

    fn count(&mut self, event: &KnownEvent, slot: Option<usize>) -> Result<()> {
        let (count, limit) = self.counts.entry((event.story, slot)).or_insert((0, event.max_times));
        ensure!(*limit == event.max_times, "同一剧情不能改变次数上限");
        ensure!(limit.is_none_or(|max| *count < max.get()), "剧情已达到次数上限");
        *count = count.checked_add(1).context("剧情计数溢出")?;
        match event.source {
            EventSource::Chain { slot, series, step, .. } => {
                let previous = self.chains.entry((slot, series)).or_default();
                ensure!(step.get() - 1 == *previous, "支援连续事件跳段或重复");
                *previous = step.get();
            }
            EventSource::UniqueLevel { skill, before, after } => {
                ensure!(
                    self.unique.is_none_or(|last| last == (skill, before)) && after > before,
                    "固有技能或升级前等级不符"
                );
                self.unique = Some((skill, after));
            }
            _ => {}
        }
        Ok(())
    }
}

// 内部标签的无参数变体也要拒绝多余字段。
fn no_details<'de, D: serde::Deserializer<'de>>(input: D) -> std::result::Result<(), D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    Empty::deserialize(input).map(|_| ())
}

// 三局中剧情号唯一对应的事件、时机与选项数。只校验输入，不据此生成剧情或计算收益。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Story {
    event: u32,
    timing: u8,
    options: u8,
}

impl Story {
    fn find(id: u32) -> Result<Option<&'static Self>> {
        static STORIES: std::sync::OnceLock<Result<BTreeMap<u32, Story>, String>> = std::sync::OnceLock::new();
        let table = STORIES
            .get_or_init(|| {
                serde_json::from_str(include_str!("../../../../../data/observed_stories.json"))
                    .map_err(|err| err.to_string())
            })
            .as_ref()
            .map_err(|err| anyhow::anyhow!("实录剧情表无效 {err}"))?;
        Ok(table.get(&id))
    }
}

impl KnownEvents {
    pub(in crate::game) fn check_groups(&self) -> Result<()> {
        let (Self::Begin { events, .. } | Self::End { events, .. }) = self;
        let mut groups = BTreeSet::new();
        let mut stories = BTreeSet::new();
        for event in events {
            let slot = match event.source {
                EventSource::Support { slot, .. } | EventSource::Chain { slot, .. } => Some(slot),
                _ => None,
            };
            ensure!(stories.insert((event.story, slot)), "同一阶段出现重复剧情");
            if let Some(group) = event.exclusive_group {
                ensure!(groups.insert(group), "同一阶段出现互斥剧情");
            }
        }
        Ok(())
    }
}

impl KnownEvent {
    pub(super) fn before_race(&self) -> Result<bool> {
        Ok(Story::find(self.story)?.is_some_and(|r| r.timing == 2))
    }

    pub(super) fn after_race(&self) -> Result<bool> {
        Ok(self.source != EventSource::Ending && Story::find(self.story)?.is_some_and(|r| r.timing == 3))
    }

    fn check_recorded(&self, game: &EventTarget<'_>) -> Result<()> {
        let Some(rule) = Story::find(self.story)? else {
            return Ok(());
        };
        match rule.timing {
            1 => ensure!(game.stage == Stage::Begin, "剧情不是行动前事件"),
            2 | 3 => ensure!(game.stage == Stage::End && game.raced, "比赛剧情缺少实际比赛"),
            6 => ensure!(game.stage == Stage::End, "剧情不是行动后事件"),
            _ => bail!("未支持的事件时点"),
        }
        let selected = self.choice.map(|c| c.total.get());
        ensure!(
            selected.map_or(rule.options <= 1, |n| n == rule.options),
            "剧情 {} 缺少实际选择或选项数不符",
            self.story
        );
        ensure!(
            matches!(rule.event, 3007..=3009) == matches!(self.source, EventSource::UniqueLevel { .. }),
            "固有升档来源不符"
        );
        if matches!(self.source, EventSource::Chain { .. }) {
            ensure!(rule.event == 10002, "非连续剧情不能推进支援段数");
        }
        match rule.event {
            10002 => match self.source {
                EventSource::Chain { series, step, .. } => {
                    let number = self.story % 1000;
                    ensure!(
                        u32::from(step.get()) == number && series.get() == self.story - number + 1,
                        "支援连续剧情编号与实际段数不符"
                    );
                }
                EventSource::Guest { .. } if self.story % 1000 == 1 => {}
                _ => bail!("已知连续剧情不能伪作其他来源"),
            },
            7017 => ensure!(self.source == EventSource::ExtraTraining, "追加训练来源不符"),
            10012 => ensure!(self.source == EventSource::MoodLoss, "掉干劲来源不符"),
            _ => {}
        }
        Ok(())
    }

    fn check_card(&self, game: &EventTarget<'_>, slot: Option<usize>) -> Result<()> {
        let card = match self.source {
            EventSource::Support { card, .. } | EventSource::Chain { card, .. } | EventSource::Guest { card } => card,
            _ => {
                ensure!(!(800000000..900000000).contains(&self.story), "支援剧情缺少来源卡");
                return Ok(());
            }
        };
        ensure!((800000000..900000000).contains(&self.story), "非支援剧情不能冒用卡槽");
        let id = (self.story - 800000000) / 1000;
        let chara = if let Some(slot) = slot {
            game.deck.get(slot).context("支援卡槽越界")?.data.chara_id
        } else {
            umaai_core::Data::get()?
                .card
                .get(&card.to_string())
                .context("未知卡组外卡片")?
                .chara_id
        };
        ensure!(
            if id < 10000 { id == chara } else { id == card },
            "剧情编号与来源卡不符"
        );
        Ok(())
    }

    fn check(&self, game: &EventTarget<'_>, day: u8) -> Result<Option<usize>> {
        let story = self.story;
        let own = 500_000_000 + game.uma.chara_id() * 1000;
        ensure!((400000000..900000000).contains(&story), "缺少真实剧情编号");
        ensure!(
            !matches!(
                story,
                400000001 | 400000035 | 400000040 | 400000100..=400000106 | 400000400 | 400011000..=400011999 | 801000003
                    | 501009713
            ) && !matches!(story.checked_sub(own), Some(100..=102 | 303..=317 | 718 | 732 | 733))
                && (!(809049000..=809049999).contains(&story) || story == 809049031),
            "剧情 {story} 已有专门的结算入口"
        );
        if let Some(choice) = self.choice {
            ensure!(choice.selected <= choice.total, "选择序号超过实际选项数");
        }
        if (500000000..600000000).contains(&story) {
            ensure!((own..own + 1000).contains(&story), "育成马剧情与当前角色不符");
        }
        ensure!(
            (story == 400000091) == (self.source == EventSource::Reporter)
                && (story == own + 111) == (self.source == EventSource::Ending),
            "记者或结局剧情归属不符"
        );
        if story == 809049031 {
            ensure!(
                game.stage == Stage::Begin
                    && matches!(self.source, EventSource::Support { card: 30257 | 10128, .. })
                    && self.choice.is_some_and(|c| c.total.get() == 2),
                "塔克独立事件须登记实际卡槽及两项中的选择"
            );
        }
        ensure!(
            matches!(story, 400000009..=400000011 | 400000031) == (self.source == EventSource::Staff),
            "训练工作人员剧情归属不符"
        );
        let support = match self.source {
            EventSource::Support { slot, card } | EventSource::Chain { slot, card, .. } => {
                let active = game.deck.get(slot).context("事件卡槽越界")?;
                ensure!(active.card_id == card, "事件卡号与卡槽不符");
                ensure!(
                    self.effects.bonds.iter().all(|&(i, _)| i == slot),
                    "支援事件牵绊与卡槽不符"
                );
                Some(slot)
            }
            EventSource::Guest { card } => {
                ensure!(
                    card > 0 && !game.deck.iter().any(|c| c.card_id == card) && self.effects.bonds.is_empty(),
                    "卡组外事件不能冒用编组内卡片或牵绊"
                );
                None
            }
            EventSource::ExtraTraining => {
                ensure!(
                    game.stage == Stage::End && game.trained && self.choice.is_some_and(|c| c.total.get() == 2),
                    "追加训练须有成功训练与实际选项"
                );
                None
            }
            EventSource::MoodLoss => {
                ensure!(
                    self.effects.motivation < 0
                        || (game.generated
                            && story == 501029518
                            && game.uma.motivation == 1
                            && game.uma.flags.positive_thinking_count == 0
                            && self.effects.motivation == 0)
                        || (self.effects.motivation == 0
                            && self.effects.flags.as_ref().is_some_and(|f| {
                                f.positive_thinking_count < game.uma.flags.positive_thinking_count
                            })),
                    "缺少掉干劲或正向思考抵消的结果"
                );
                None
            }
            EventSource::Staff => {
                use umasim::game::PersonType::{Reporter, Yayoi};
                let staff = if story == 400000031 { Reporter } else { Yayoi };
                ensure!(game.trained && game.stage == Stage::End, "工作人员事件需要成功训练");
                for &(slot, _) in &self.effects.bonds {
                    ensure!(
                        game.persons.get(slot).is_some_and(|p| p.person_type == staff),
                        "工作人员牵绊归属错误"
                    );
                }
                None
            }
            EventSource::Reporter => {
                ensure!(
                    game.stage == Stage::End && day == 78 && game.raced,
                    "记者结局奖励需要实际决赛"
                );
                None
            }
            EventSource::Ending => {
                ensure!(game.stage == Stage::End && day == 78 && game.raced, "缺少决赛结局");
                None
            }
            EventSource::Uma | EventSource::UniqueLevel { .. } => None,
        };
        self.check_card(game, support)?;
        self.check_recorded(game)?;
        Ok(support)
    }
}

impl IslandGame {
    pub(in crate::game) fn set_opening_unique(&mut self, skill: u32, level: u8) -> Result<()> {
        ensure!(self.day()? == 1 && self.stage == Stage::Begin, "仅开局可初始化固有技能");
        self.event_progress.open_unique(skill, level)
    }

    /// 已登记的角色固有技能及等级，包括回放开局值和后续升档。
    pub fn observed_unique(&self) -> Option<(u32, u8)> {
        self.event_progress.observed_unique()
    }
}

struct EventStage<'a> {
    progress: &'a mut EventProgress,
    races: &'a mut Races,
    target: EventTarget<'a>,
}

impl IslandGame {
    fn common_stage(&mut self) -> EventStage<'_> {
        let raced = self.race_entered();
        let target = EventTarget {
            uma: &mut self.base.uma,
            persons: &mut self.persons,
            deck: &mut self.base.deck,
            hints: &mut self.hints,
            stage: self.stage,
            raced,
            generated: self.experiment.is_some(),
            trained: matches!(self.event_progress.action, Some(AfterAction::Training { .. })),
        };
        EventStage {
            progress: &mut self.event_progress,
            races: &mut self.races,
            target,
        }
    }

    pub(super) fn apply_effects(&mut self, effects: &EventEffects) -> Result<()> {
        effects.apply(&mut self.common_stage().target)
    }

    pub(super) fn apply_fixed(&mut self, day: u8, fixed: Option<FixedEvent>) -> Result<()> {
        self.common_stage().fixed(day, fixed)
    }

    pub(super) fn apply_known_events(&mut self, day: u8, events: &[KnownEvent]) -> Result<()> {
        self.common_stage().apply(day, events)
    }
}

impl EventStage<'_> {
    fn fixed(&mut self, day: u8, fixed: Option<FixedEvent>) -> Result<()> {
        match (day, fixed) {
            (1, Some(FixedEvent::Debut)) => EventEffects {
                stats: [0, 0, 0, 0, 0, 120],
                ..Default::default()
            }
            .apply(&mut self.target),
            (25 | 49, Some(FixedEvent::NewYear { choice: 1..=3, effects })) => effects.apply(&mut self.target),
            (31 | 55, Some(FixedEvent::Inheritance { effects, aptitudes })) => {
                ensure!(
                    effects.bonds.is_empty()
                        && effects.flags.is_none()
                        && effects.motivation == 0
                        && effects.max_vital == 0
                        && effects.vital == 0,
                    "继承只能提交属性、上限、技能、灵感与适性"
                );
                let before = self.target.uma.clone();
                let previous = self.races.observed();
                if let Some(aptitudes) = aptitudes {
                    self.races.set_aptitudes(aptitudes)?;
                }
                effects.apply(&mut self.target)?;
                ensure!(
                    before != *self.target.uma || previous != self.races.observed(),
                    "继承结果不能是空占位"
                );
                Ok(())
            }
            (1, _) => bail!("T1 缺少角色登场记录"),
            (25 | 49, _) => bail!("T{day} 缺少新年选择或结果"),
            (31 | 55, _) => bail!("T{day} 缺少继承结果"),
            (_, None) => Ok(()),
            _ => bail!("T{day} 与固定事件不符"),
        }
    }

    fn apply(&mut self, day: u8, events: &[KnownEvent]) -> Result<()> {
        for event in events {
            let slot = event.check(&self.target, day)?;
            self.progress.count(event, slot)?;
            event.effects.apply(&mut self.target)?;
        }
        Ok(())
    }
}

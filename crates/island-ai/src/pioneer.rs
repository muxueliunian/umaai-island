//! 台服小黑板 v1 适配。每一帧携带截至当前决策点的事实，不在帧间保留推演状态。

mod board;
mod cards;
mod construction;

use anyhow::{Context, Result, ensure};
use island_core::game::restore::{
    Bonds, DeckInput, EventInput, HomeInput, ObservedPanel, OnlineFrame, PlanningInput, RaceInput, SkillTip,
    StateInput, TuckerEffect, TuckerEvent, TuckerInput,
};
use island_core::{Action, Aptitudes, IslandData, SCENARIO_ID};
use serde::Deserialize;
use serde_json::Value;
use umaai::protocol::StoryStatus;

use board::{Board, Home, Island};
use cards::{Skill, Success, Support};

/// 一次行动、规划或事件的还原输入。行动面板只用于双检，不能作为推演收益。
#[derive(Debug)]
pub struct PioneerDecision {
    /// 本局已经发生的事实和当前决策面。
    pub frame: OnlineFrame,
    /// 仅在建设规划阶段存在。
    pub planning: Option<PlanningInput>,
    /// 仅在行动阶段存在，强制目标赛为空列表。
    pub observed_panels: Option<Vec<ObservedPanel>>,
    /// 待选事件与局面分别解码。资料不全时仍须核验本帧局面。
    pub event: Option<Result<PioneerEvent, EventIssue>>,
}

/// 处于按钮选择前的服务器事件与可选的台服剧情文本。
#[derive(Debug)]
pub struct PioneerEvent {
    /// 服务端事件实例、剧情编号、可选按钮及可用的奖励预览。
    pub input: EventInput,
    /// 发送插件可识别的剧情。没有文本时仍可使用本地效果或服务器预览。
    pub story: Option<StoryStatus>,
    /// 本日行动是否已经结算。
    pub after_action: bool,
}

/// 事件资料解析失败时仍可确认的时点、标识与按钮。
#[derive(Debug)]
pub struct EventIssue {
    /// 本日行动是否已经结算。
    pub after_action: bool,
    /// 服务器是否下发了奖励预览。
    pub has_preview: bool,
    /// 可识别的事件实例编号。
    pub event_id: Option<u32>,
    /// 可识别的剧情编号。
    pub story_id: Option<u32>,
    /// 可识别的剧情标题。
    pub title: Option<String>,
    /// 实际按钮编号，保持原顺序。
    pub choice_numbers: Vec<u32>,
    /// 无法还原本次事件的原因。
    pub reason: String,
}

impl Chara {
    fn pending_event(
        &self,
        base: &Base,
        event: Option<&Value>,
        after_action: bool,
    ) -> Result<PioneerEvent, EventIssue> {
        let parse = || -> Result<PioneerEvent> {
            let input = EventInput::deserialize(event.context("缺少 Pioneer 事件实例")?)
                .context("无法解析待选事件")?
                .with_learned_skills(self.skill_array.iter().map(|s| s.skill_id));
            let story = base
                .story
                .as_ref()
                .map(StoryStatus::deserialize)
                .transpose()
                .context("无法解析 URA 剧情资料")?;
            ensure!(base.story_id == Some(input.story_id), "事件与通用段剧情编号冲突");
            if let Some(story) = &story {
                ensure!(story.id == input.story_id, "事件与剧情文本编号冲突");
            }
            Ok(PioneerEvent { input, story, after_action })
        };
        parse().map_err(|error| {
            let raw = event.unwrap_or(&Value::Null);
            EventIssue {
                after_action,
                has_preview: !raw["choice_reward_array"].is_null(),
                event_id: u32::deserialize(&raw["event_id"]).ok(),
                story_id: u32::deserialize(&raw["story_id"]).ok().or(base.story_id),
                title: base.story.as_ref().and_then(|s| s["Name"].as_str()).map(str::to_owned),
                choice_numbers: Vec::deserialize(&raw["choice_numbers"]).unwrap_or_default(),
                reason: format!("{error:#}"),
            }
        })
    }
}

/// 按台服主表的最高档位限制评价查表分数。展示的预测分本身不受限。
pub fn rank_lookup_score(score: i32) -> Result<i32> {
    Ok(score.min(cards::top_rank_score()?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    base_game: Base,
    pioneer: Pioneer,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Base {
    scenario_id: u32,
    uma_id: u32,
    turn: u8,
    card_id: [u32; 6],
    skill_score: i32,
    source: Option<String>,
    story_id: Option<u32>,
    story: Option<Value>,
    is_after_training: Option<bool>,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Train,
    Plan,
    Event,
}

#[derive(Deserialize)]
struct Pioneer {
    version: u8,
    stage: Stage,
    event: Option<Value>,
    chara_info: Chara,
    home_info: Home,
    race_condition_array: Vec<Race>,
    pioneer_data_set: Island,
    history: History,
}

#[derive(Deserialize)]
struct Race {
    program_id: u32,
}

#[derive(Deserialize)]
struct History {
    complete: bool,
    incomplete_reason: Option<String>,
    train_click_counts: [u32; 5],
    skill_pt_spent: i32,
    tickets: Option<u8>,
    race_history: Vec<RaceInput>,
    events_seen: Vec<TuckerEvent>,
    active: TuckerEffect,
    next: TuckerEffect,
    trains: Vec<Success>,
}

#[derive(Deserialize)]
struct Chara {
    turn: u8,
    playing_state: u8,
    scenario_id: u32,
    card_id: u32,
    route_id: u32,
    route_race_id_array: Vec<u32>,
    speed: i32,
    stamina: i32,
    power: i32,
    guts: i32,
    wiz: i32,
    max_speed: i32,
    max_stamina: i32,
    max_power: i32,
    max_guts: i32,
    max_wiz: i32,
    vital: i32,
    max_vital: i32,
    motivation: i32,
    fans: u32,
    skill_point: i32,
    proper_ground_turf: u8,
    proper_ground_dirt: u8,
    proper_distance_short: u8,
    proper_distance_mile: u8,
    proper_distance_middle: u8,
    proper_distance_long: u8,
    proper_running_style_nige: u8,
    proper_running_style_senko: u8,
    proper_running_style_sashi: u8,
    proper_running_style_oikomi: u8,
    skill_array: Vec<Skill>,
    skill_tips_array: Vec<SkillTip>,
    chara_effect_id_array: Vec<u32>,
    training_level_info_array: Vec<Level>,
    support_card_array: [Support; 6],
    evaluation_info_array: Vec<Evaluation>,
}

#[derive(Deserialize)]
struct Level {
    command_id: u16,
    level: u8,
}

#[derive(Deserialize)]
struct Evaluation {
    target_id: u32,
    evaluation: u8,
    is_outing: u8,
    story_step: u8,
    is_appear: u8,
}

// T3 的规划在行动前，后四次在评价后。所有历史截点和站位均以这个时点为准。
struct Turn {
    day: u8,
    stage: Stage,
    after_action: bool,
    camp: bool,
    ordinary: [u8; 5],
}

impl Turn {
    fn after_action(&self) -> bool {
        self.after_action
    }

    fn plan(&self) -> bool {
        self.stage == Stage::Plan
    }

    fn verify(&self) -> bool {
        self.stage == Stage::Train
    }

    fn levels(&self) -> [u8; 5] {
        if self.camp { [5; 5] } else { self.ordinary }
    }
}

impl Chara {
    fn decision_point(&self, base: &Base, stage: Stage) -> Result<Turn> {
        let day = self.turn;
        let after_action = match stage {
            Stage::Train => false,
            Stage::Plan => day != 3,
            Stage::Event => base.is_after_training.context("事件缺少本日行动时点")?,
        };
        let expected = match stage {
            Stage::Plan => 35,
            Stage::Event if after_action => 5,
            _ => 1,
        };
        ensure!(self.playing_state == expected, "决策阶段与角色状态冲突");
        ensure!(
            base.scenario_id == SCENARIO_ID && self.scenario_id == SCENARIO_ID,
            "帧不属于无人岛"
        );
        ensure!((1..=78).contains(&day) && base.turn == day - 1, "通用段与剧本回合不符");
        Ok(Turn {
            day,
            stage,
            after_action,
            camp: Action::Train(0).command_id(day)? != Action::Train(0).command_id(1)?,
            ordinary: self.ordinary()?,
        })
    }

    fn deck(&self, base: &Base) -> Result<DeckInput> {
        let deck = cards::deck(self.card_id, &self.support_card_array)?;
        ensure!(
            base.uma_id == deck.uma_id && base.card_id == deck.cards,
            "通用段与剧本编组不符"
        );
        Ok(deck)
    }

    fn constraints(&self, turn: &Turn, home: &Home, races: Vec<Race>, history: Vec<RaceInput>) -> Result<HomeInput> {
        let mut input = HomeInput {
            route_id: Some(self.route_id),
            race_history: history,
            ..HomeInput::default()
        };
        if !turn.after_action() {
            home.apply(&mut input)?;
        }
        if !turn.plan() && !turn.after_action() {
            let offered = races.into_iter().map(|r| r.program_id).collect();
            input.set_entries(self.card_id, turn.day, &self.route_race_id_array, offered)?;
        }
        Ok(input)
    }

    fn evaluation(&self, id: u32) -> Result<&Evaluation> {
        let mut rows = self.evaluation_info_array.iter().filter(|e| e.target_id == id);
        let row = rows.next().with_context(|| format!("缺少成员 {id} 的牵绊"))?;
        ensure!(rows.next().is_none(), "成员 {id} 牵绊重复");
        Ok(row)
    }

    fn ordinary(&self) -> Result<[u8; 5]> {
        let mut levels = [0; 5];
        for (slot, level) in levels.iter_mut().enumerate() {
            let id = Action::Train(slot as u8).command_id(1)?.context("缺少普通训练编号")?;
            let mut rows = self.training_level_info_array.iter().filter(|l| l.command_id == id);
            *level = rows.next().with_context(|| format!("缺少训练 {id} 的等级"))?.level;
            ensure!(rows.next().is_none(), "训练 {id} 的等级重复");
        }
        Ok(levels)
    }

    fn aptitudes(&self) -> Aptitudes {
        Aptitudes {
            ground: [self.proper_ground_turf, self.proper_ground_dirt],
            distance: [
                self.proper_distance_short,
                self.proper_distance_mile,
                self.proper_distance_middle,
                self.proper_distance_long,
            ],
            style: [
                self.proper_running_style_nige,
                self.proper_running_style_senko,
                self.proper_running_style_sashi,
                self.proper_running_style_oikomi,
            ],
        }
    }

    fn tucker(&self, deck: &DeckInput, history: &mut History, blocked: bool) -> Result<Option<TuckerInput>> {
        let Some(slot) = deck.cards.iter().position(|code| matches!(code / 10, 10128 | 30257)) else {
            return Ok(None);
        };
        let card = self.evaluation(slot as u32 + 1)?;
        let stage = if card.is_appear == 0 && !history.events_seen.is_empty() {
            3
        } else if card.is_outing == 1 {
            2
        } else {
            u8::from(history.events_seen.iter().any(|e| e.story_id == 809049001))
        };
        Ok(Some(TuckerInput {
            card_slot: slot.try_into()?,
            stage,
            outgoing_used: card.story_step,
            history_complete: history.complete,
            events_seen: std::mem::take(&mut history.events_seen),
            active: Some(if blocked {
                TuckerEffect::default()
            } else {
                std::mem::take(&mut history.active)
            }),
            next: Some(std::mem::take(&mut history.next)),
        }))
    }

    fn state(
        self,
        turn: &Turn,
        deck: &DeckInput,
        history: History,
        board: Board,
        skill_score: i32,
        data: &IslandData,
    ) -> Result<StateInput> {
        let through = if turn.after_action() { turn.day } else { turn.day - 1 };
        let counts = cards::friend_counts(deck, data, &history.trains, history.train_click_counts, through)?;
        let mut bonds = [0; 6];
        for (slot, bond) in bonds.iter_mut().enumerate() {
            *bond = self.evaluation(slot as u32 + 1)?.evaluation;
        }
        Ok(StateInput {
            turn: turn.day,
            value_scale: "displayed".into(),
            five_status: [self.speed, self.stamina, self.power, self.guts, self.wiz],
            five_status_limit: [
                self.max_speed,
                self.max_stamina,
                self.max_power,
                self.max_guts,
                self.max_wiz,
            ],
            vital: self.vital,
            max_vital: self.max_vital,
            motivation: self.motivation,
            skill_pt: self.skill_point,
            skill_pt_spent: history.skill_pt_spent,
            skill_score,
            fans: self.fans,
            training_levels: turn.levels(),
            ordinary_levels: Some(turn.ordinary),
            train_click_counts: Some(history.train_click_counts),
            bonds,
            noncard_bonds: Bonds {
                yayoi: self.evaluation(102)?.evaluation,
                reporter: self.evaluation(103)?.evaluation,
            },
            noncard_positions: board.staff,
            pj_total: board.pj_total,
            hints: board.hints,
            seats: board.seats,
            friend_counts: Some(counts),
            group_buff_active: cards::group_effect(&deck.cards, &self.chara_effect_id_array)?,
            learned_skills: cards::learned(&self.skill_array)?,
            race_aptitudes: self.aptitudes(),
            skill_tips: self.skill_tips_array,
            chara_effects: self.chara_effect_id_array,
        })
    }
}

/// 解码完整小黑板帧，拒绝异剧本、错位的通用段、未知阶段和不完整历史。
/// 调用方须先初始化引擎静态数据，并在行动搜索前调用还原根的 `verify_panels`。
pub fn decode(frame: &Value, data: &IslandData) -> Result<PioneerDecision> {
    let Envelope { base_game: base, pioneer } = Envelope::deserialize(frame).context("台服无人岛帧格式错误")?;
    let Pioneer {
        version,
        stage,
        event,
        chara_info: c,
        home_info,
        race_condition_array,
        pioneer_data_set: island,
        mut history,
    } = pioneer;
    ensure!(version == 1, "不支持的无人岛帧版本 {version}");
    if !history.complete {
        let reason = history
            .incomplete_reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(reason) = reason {
            anyhow::bail!("本局历史不完整，无法提供无人岛建议（{reason}）");
        }
        anyhow::bail!("本局历史不完整，无法提供无人岛建议");
    }
    let turn = c.decision_point(&base, stage)?;
    let deck = c.deck(&base)?;
    let event = if stage == Stage::Event {
        ensure!(base.source.as_deref() == Some("event"), "事件与通用段来源冲突");
        Some(c.pending_event(&base, event.as_ref(), turn.after_action()))
    } else {
        ensure!(
            event.is_none() && base.source.as_deref() != Some("event"),
            "待选事件不能作为行动或建设"
        );
        None
    };
    let home = c.constraints(
        &turn,
        &home_info,
        race_condition_array,
        std::mem::take(&mut history.race_history),
    )?;
    let mut board = island.board(&home_info, &home, &turn)?;
    let observed_panels = turn.verify().then(|| std::mem::take(&mut board.observed));
    let (construction, planning) = island.construction(&turn, history.tickets, data)?;
    let blocked = turn.camp || home.goal_due.is_some_and(|goal| goal.condition_type == 1);
    let tucker = c.tucker(&deck, &mut history, blocked)?;
    let state = c.state(&turn, &deck, history, board, base.skill_score, data)?;
    Ok(PioneerDecision {
        frame: OnlineFrame {
            deck,
            state,
            construction,
            tucker,
            home_constraints: home,
        },
        planning,
        observed_panels,
        event,
    })
}

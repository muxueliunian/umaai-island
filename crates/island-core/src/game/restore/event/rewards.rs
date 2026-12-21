//! 台服奖励预览。select_index 对应真实按钮，同号多行是互斥结果。

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rand::Rng;
use serde::Deserialize;
use umaai::protocol::StoryChoice;
use umaai_core::UmaFlags;
use umaai_core::gamedata::{ActionValue, EventChoice, EventData, ExtraStatus};
use umasim::game::{FriendOutState, Game, PersonType};

use super::{EventInput, IslandGame};
use crate::Action;
use crate::game::rewards::TrainerEffects;

#[derive(Debug, Clone, Deserialize)]
pub(super) struct RewardRow {
    pub(super) select_index: u32,
    gain_param_array: Vec<Param>,
    prob: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
struct Param {
    display_id: u32,
    effect_value_0: i32,
    effect_value_1: i32,
    effect_value_2: i32,
}

fn stat_slot(value: &mut ActionValue, key: i32) -> Result<&mut i32> {
    match key {
        1..=5 => Ok(&mut value.status_pt[(key - 1) as usize]),
        10 => Ok(&mut value.vital),
        11 => Ok(&mut value.max_vital),
        20 => Ok(&mut value.motivation),
        30 => Ok(&mut value.status_pt[5]),
        _ => bail!("未知奖励参数 {key}"),
    }
}

impl RewardRow {
    // 允许预览省略共通奖励，已经列出的每项须与本体吻合且只能出现一次。
    pub(super) fn check_third_outing(&self, game: &IslandGame) -> Result<()> {
        ensure!(
            self.prob != Some(0) && !self.gain_param_array.is_empty(),
            "第三段外出预览无效"
        );
        let (mut value, specialty) = game.third_outing_preview(self.select_index)?;
        let mut specialty = i32::from(specialty);
        if game.uma.flags.aijiao {
            value.friendship += 2;
        }
        let take = |expected: &mut i32, amount: i32| amount > 0 && amount == std::mem::take(expected);
        for p in &self.gain_param_array {
            let matches = match (p.display_id, p.effect_value_0, p.effect_value_1) {
                (1, key, n) => take(stat_slot(&mut value, key)?, n),
                (4, 9049, n) => take(&mut value.friendship, n),
                (13, n, 0) => value.status_pt[..5].iter_mut().all(|v| take(v, n)),
                (46, n, 0) => take(&mut specialty, n),
                _ => false,
            };
            ensure!(matches && p.effect_value_2 == 0, "塔克第三段外出预览与本体奖励冲突");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Skills {
    skill_groups: BTreeMap<u32, (u32, u8)>,
}

/// 一个按钮内的一种可能结果，包含各项奖励及可确认的实收增量。
pub type EventOutcome = Vec<EventGain>;

/// 一笔待选事件奖励。受上限或状态限制的数值同时提供名义值和实际增量。
#[derive(Debug, PartialEq)]
pub enum EventGain {
    /// 技能灵感。不同稀有度分别累计等级。
    Tip {
        /// 台服技能编号。
        id: u32,
        /// 技能稀有度，2 表示金技能。
        rarity: u8,
        /// 奖励标注的等级。
        levels: i32,
        /// 受同组上限限制后实收的等级。
        added: i32,
    },
    /// 直接习得的技能编号，已持有本技能或上位技能时第二项为假。
    Learned(u32, bool),
    /// 五维与技能 Pt 的固定奖励。
    StatusPt([i32; 6]),
    /// 体力原始增量、实际增量。
    Vital(i32, i32),
    /// 干劲原始增量、实际增量。
    Motivation(i32, i32),
    /// 体力上限原始增量、实际增量。
    MaxVital(i32, i32),
    /// 发展 Pt。
    Development(u16),
    /// 含爱娇的牵绊增量、实际增量。
    Friendship(i32, i32),
    /// 结算时确定目标的属性奖励。
    Extra(ExtraStatus),
    /// 获得的角色状态。
    Added(UmaFlags),
    /// 被一层幸运体质抵挡的负面状态。
    Protected(UmaFlags),
    /// 治疗的角色状态。
    Removed(UmaFlags),
    /// 解锁塔克外出。
    Unlock,
    /// 塔克本地解锁分支，选择回复体力时为真。
    TuckerUnlock(bool),
    /// 塔克第三段外出，回复分支记录实收体力，另一分支为五维与技能 Pt。
    TuckerThird(Option<i32>),
    /// 塔克外出追加事件的发展 Pt 与技能 Pt。
    TuckerBonus(u32, i32),
}

static SKILLS: LazyLock<serde_json::Result<Skills>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../../../data/tw_pioneer.json")));

#[derive(Clone, Debug, PartialEq)]
struct Tip {
    id: u32,
    group: u32,
    rarity: u8,
    levels: u8,
}

impl Tip {
    fn new(id: u32, amount: i32) -> Result<Self> {
        let skills = SKILLS.as_ref().map_err(|e| anyhow!("台服技能表读取失败：{e}"))?;
        let &(group, rarity) = skills.skill_groups.get(&id).context("未知灵感技能")?;
        ensure!((1..=5).contains(&amount), "灵感等级越界");
        Ok(Self {
            id,
            group,
            rarity,
            levels: amount as u8,
        })
    }

    fn apply(&self, game: &mut IslandGame) -> Result<()> {
        game.add_skill_hint(self.group, self.rarity, self.levels)
    }
}

// 台服 skill_data 的两项无适性条件回复技能均为 217 分。上位技能已学时不再得分。
#[derive(Clone, Debug, PartialEq)]
struct RecoverySkill {
    id: u32,
    new: bool,
}

impl RecoverySkill {
    const GRADE: i32 = 217;

    fn resolve(id: u32, learned: &[u32]) -> Result<Self> {
        let higher = match id {
            200352 => 200351,
            200382 => 200381,
            _ => bail!("未支持的直接习得技能 {id}"),
        };
        ensure!(
            id != 200352 || !learned.contains(&200353),
            "弯道回复负面技能的替换规则未核实"
        );
        Ok(Self {
            id,
            new: !learned.contains(&id) && !learned.contains(&higher),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Gain {
    row: EventChoice,
    target: Option<usize>,
    tips: Vec<Tip>,
    skills: Vec<RecoverySkill>,
    unlock: bool,
    development: u16,
    // 台服已提供倍率后数值且引擎也会处理友人倍率时，才需要屏蔽。
    mask_friend_bonus: bool,
}

impl Gain {
    // 数值表的牵绊必须绑定成员，灵感必须按技能入账，不能另加一份总等级。
    pub(super) fn from_value(mut value: ActionValue, target: Option<usize>, skills: &[u32]) -> Result<Self> {
        ensure!(target.is_some() == (value.friendship != 0), "事件牵绊归属不明");
        let levels = std::mem::take(&mut value.hint_level);
        ensure!(skills.is_empty() == (levels == 0), "URA 灵感缺少技能名或等级");
        let mut gain = Self {
            row: EventChoice { value, ..Default::default() },
            target,
            ..Default::default()
        };
        for &id in skills {
            gain.add_tip(id, levels)?;
        }
        Ok(gain)
    }

    pub(super) fn add_tip(&mut self, id: u32, levels: i32) -> Result<()> {
        self.tips.push(Tip::new(id, levels)?);
        Ok(())
    }

    pub(super) fn learn(&mut self, id: u32, learned: &[u32]) -> Result<()> {
        ensure!(!self.skills.iter().any(|s| s.id == id), "直接习得技能重复 {id}");
        self.skills.push(RecoverySkill::resolve(id, learned)?);
        Ok(())
    }

    pub(super) fn condition(&mut self, id: u32) -> Result<()> {
        TrainerEffects::add_event_condition(&mut self.row, id)
    }

    fn new_skills(&self) -> u16 {
        // 每项只允许出现一次，当前支持两个技能。
        self.skills.iter().filter(|s| s.new).count() as u16
    }

    fn skill_score(&self) -> i32 {
        i32::from(self.new_skills()) * RecoverySkill::GRADE
    }

    fn same_settlement(&self, other: &Self) -> bool {
        // 预览名称按技能编号显示，结算账本只区分技能组和稀有度。
        let tip = |t: &Tip| (t.group, t.rarity, t.levels);
        self.row == other.row
            && self.target == other.target
            && self.unlock == other.unlock
            && self.development == other.development
            && self.skills == other.skills
            && self.mask_friend_bonus == other.mask_friend_bonus
            && self.tips.iter().map(tip).eq(other.tips.iter().map(tip))
    }

    // 只有技能 Pt +3 和可选的发展 Pt 才能单独比较补券时机。
    fn outing_development(&self) -> Option<u16> {
        let mut expected = Self {
            development: self.development,
            mask_friend_bonus: self.mask_friend_bonus,
            ..Default::default()
        };
        expected.row.value.status_pt[5] = 3;
        self.same_settlement(&expected).then_some(self.development)
    }

    // 塔克本地模型和实测预览均按倍率后、封顶前的奖励核对，避免已满状态掩盖差异。
    fn matches_tucker(&self, game: &IslandGame, story: u32, number: u32) -> Result<bool> {
        let mut expected = Self {
            mask_friend_bonus: self.mask_friend_bonus,
            ..Default::default()
        };
        match story {
            809049004 => {
                let (slot, reward) = game.unlock_preview(number == 1)?;
                expected.row.value = reward;
                expected.target = Some(slot);
                expected.unlock = true;
                TrainerEffects::add_event_condition(&mut expected.row, 26)?;
                if number == 2 {
                    expected.add_tip(200382, 5)?;
                }
            }
            400011111 => return Ok(self.outing_development() == Some(game.outing_bonus(number == 1)?)),
            _ => return Ok(false),
        }
        Ok(self.same_settlement(&expected))
    }

    // 台服给出含爱娇的总增量；理事长加练固定为 5。基策与结算都从同一基础值加回一次。
    pub(super) fn observed_bond(&mut self, game: &IslandGame, slot: usize, amount: i32) -> Result<()> {
        ensure!(self.target.replace(slot).is_none(), "多次牵绊奖励尚未支持");
        let base = amount - if game.uma.flags.aijiao { 2 } else { 0 };
        ensure!(base > 0, "牵绊基础值无效");
        self.row.value.friendship = base;
        Ok(())
    }

    fn stat(&mut self, key: i32, gain: i32) -> Result<()> {
        let dest = stat_slot(&mut self.row.value, key)?;
        *dest = dest.checked_add(gain).context("奖励数值越界")?;
        Ok(())
    }

    fn random_stats(&mut self, count: u8, value: i32) -> Result<()> {
        ensure!(self.row.extra_status.is_none(), "多次随机属性尚未支持");
        self.row.extra_status = Some(ExtraStatus::Random { count, value });
        Ok(())
    }

    pub(super) fn training_gain(&mut self, command: Option<u16>, day: u8, amount: i32) -> Result<()> {
        let id = command.context("加练缺少本日训练指令")?;
        if id == 3101 {
            return self.random_stats(1, amount);
        }
        for axis in 0..5 {
            if Action::Train(axis).command_id(day)? == Some(id) {
                return self.stat(i32::from(axis) + 1, amount);
            }
        }
        bail!("加练无法对应训练指令 {id}")
    }

    fn apply_param(
        &mut self,
        p: &Param,
        card: u32,
        command: Option<u16>,
        learned: &[u32],
        game: &IslandGame,
    ) -> Result<()> {
        let (key, amount) = (p.effect_value_0, p.effect_value_1);
        let display = p.display_id;
        ensure!(p.effect_value_2 == 0, "奖励类别 {display} 含未支持的附加参数");
        ensure!((0..=10000).contains(&amount), "奖励数量越界");
        match display {
            1 | 2 => self.stat(key, if display == 1 { amount } else { -amount })?,
            4 => {
                let slot = match key {
                    9002 => game.person_index_of_type(PersonType::Yayoi),
                    9003 => game.person_index_of_type(PersonType::Reporter),
                    _ => game
                        .person_index_of_card(card)
                        .filter(|&i| game.deck.get(i).is_some_and(|c| c.data.chara_id == key as u32)),
                };
                self.observed_bond(game, slot.context("未识别预览牵绊对象")?, amount)?;
            }
            5 if card != 0 && game.person_index_of_card(card).is_none() => {}
            6 => self.add_tip(key.try_into()?, amount)?,
            7 if amount == 0 => self.learn(key.try_into()?, learned)?,
            9 => self.condition(key.try_into()?)?,
            11 if key == 9049 => self.unlock = true,
            13 if (1..=1000).contains(&key) => {
                for axis in 1..=5 {
                    self.stat(axis, key)?;
                }
            }
            14 | 34 if (1..=5).contains(&key) => {
                self.random_stats(key as u8, if display == 14 { amount } else { -amount })?;
            }
            15 | 16 => self.cure(game, if display == 15 { 6 } else { key })?,
            19 | 20 if (1..=1000).contains(&key) => {
                self.training_gain(command, game.day()?, if display == 19 { key } else { -key })?;
            }
            40 if amount == 26 && (1..=6).contains(&key) => {
                ensure!(game.uma.flags.lucky_count > 0, "预览标记幸运体质抵消，但局面没有保护");
                // 保留原始疾病，由 event_flags 在命中这一行时消耗一次保护。
                self.condition(key.try_into()?)?;
            }
            45 => {
                self.development = self
                    .development
                    .checked_add(key.try_into()?)
                    .context("发展 Pt 奖励溢出")?;
            }
            _ => bail!("未支持的台服奖励类别 {display}（参数 {key}）"),
        }
        Ok(())
    }

    pub(super) fn cure(&mut self, game: &IslandGame, count: i32) -> Result<()> {
        let ill = game.uma.flags.ill;
        ensure!(ill.bits().count_ones() <= u32::try_from(count)?, "随机治疗对象不明");
        if !ill.is_empty() || game.uma.flags.bad_trainer {
            self.row.remove_flags = Some(UmaFlags {
                ill,
                bad_trainer: game.uma.flags.bad_trainer,
                ..Default::default()
            });
        }
        Ok(())
    }

    fn data(&self, story: u32, game: &IslandGame) -> Result<EventData> {
        let mut row = self.row.clone();
        let before = game.uma.max_vital;
        let after = before.checked_add(row.value.max_vital).context("事件体力上限溢出")?;
        ensure!(after > 0, "事件后体力上限无效");
        // 台服预览给出封顶前的增量。基策与推演均先调整上限再回复体力。
        row.value.max_vital = after.min(120.max(before)) - before;
        Ok(EventData {
            id: story,
            person_index: self.target.map(i32::try_from).transpose()?,
            choices: vec![vec![row]],
            ..Default::default()
        })
    }

    fn apply(&self, story: u32, game: &mut IslandGame, rng: &mut impl Rng) -> Result<()> {
        if story == 809049004 {
            ensure!(
                self.unlock && game.friend.out_state == FriendOutState::BeforeUnlock,
                "塔克解锁时点或奖励冲突"
            );
            // 切到已解锁，避免 resolve_event 额外执行模拟器预设的解锁分支。
            game.friend.out_state = FriendOutState::AfterUnlock;
        }
        let event = self.data(story, game)?;
        // 台服预览已含卡面倍率。只屏蔽本次结算的乘算，保留剧情编号和后续友人事件。
        let masked = self.mask_friend_bonus && game.friend_event_ids.remove(&story);
        let result = game.resolve_event(&event, 0, rng);
        if masked {
            game.friend_event_ids.insert(story);
        }
        result?;
        if !self.skills.is_empty() {
            game.award_recovery_skills(self.new_skills(), self.skill_score())?;
        }
        for tip in &self.tips {
            tip.apply(game)?;
        }
        if self.development > 0 {
            let day = game.day()?;
            game.progress_mut()?.credit_online_event(day, self.development)?;
        }
        Ok(())
    }

    fn preview(&self, story: u32, game: &IslandGame) -> Result<(Preview, EventOutcome)> {
        if self.development > 0 {
            game.progress()?
                .clone()
                .credit_online_event(game.day()?, self.development)?;
        }
        let mut event = self.data(story, game)?;
        let value = &mut event.choices[0][0].value;
        let mut parts = Vec::new();
        for skill in &self.skills {
            parts.push(EventGain::Learned(skill.id, skill.new));
        }
        if !self.tips.is_empty() {
            let mut after = game.clone();
            for tip in &self.tips {
                let before = after.uma.total_hints;
                tip.apply(&mut after)?;
                let added = after.uma.total_hints - before;
                parts.push(EventGain::Tip {
                    id: tip.id,
                    rarity: tip.rarity,
                    levels: tip.levels.into(),
                    added,
                });
            }
            value.hint_level += after.uma.total_hints - game.uma.total_hints;
        }
        let gain = &self.row.value;
        if gain.status_pt != [0; 6] {
            parts.push(EventGain::StatusPt(gain.status_pt));
        }
        let cap = game.uma.max_vital + value.max_vital;
        if gain.vital != 0 {
            let vital = game.uma.vital.saturating_add(gain.vital).clamp(0, cap) - game.uma.vital;
            parts.push(EventGain::Vital(gain.vital, vital));
        }
        if gain.motivation != 0 {
            let mut uma = game.uma.clone();
            uma.add_motivation(gain.motivation);
            let added = uma.motivation - game.uma.motivation;
            parts.push(EventGain::Motivation(gain.motivation, added));
        }
        if gain.max_vital != 0 {
            parts.push(EventGain::MaxVital(gain.max_vital, value.max_vital));
        }
        if self.development > 0 {
            parts.push(EventGain::Development(self.development));
        }
        if let Some(slot) = self.target {
            let before = game.persons().get(slot).context("事件牵绊对象越界")?.friendship;
            let charm = if gain.friendship > 0 && game.uma.flags.aijiao {
                2
            } else {
                0
            };
            let gross = gain.friendship + charm;
            parts.push(EventGain::Friendship(gross, gross.min(100 - before)));
        }
        if let Some(extra) = self.row.extra_status {
            parts.push(EventGain::Extra(extra));
        }
        if let Some(flags) = &self.row.add_flags {
            if game.uma.flags.lucky_count > 0 && (flags.bad_trainer || !flags.ill.is_empty()) {
                let mut added = flags.clone();
                let blocked = UmaFlags {
                    ill: std::mem::take(&mut added.ill),
                    bad_trainer: std::mem::take(&mut added.bad_trainer),
                    ..Default::default()
                };
                parts.push(EventGain::Protected(blocked));
                if added != UmaFlags::default() {
                    parts.push(EventGain::Added(added));
                }
            } else {
                parts.push(EventGain::Added(flags.clone()));
            }
        }
        if let Some(flags) = &self.row.remove_flags {
            parts.push(EventGain::Removed(flags.clone()));
        }
        if self.unlock {
            parts.push(EventGain::Unlock);
        }
        let extras = Credits {
            development: self.development,
            skill_score: self.skill_score(),
        };
        Ok((Preview::General(event, extras), parts))
    }
}

#[derive(PartialEq)]
enum Reward {
    General(Gain),
    Tucker(u32, Option<Gain>),
}

pub(crate) struct Credits {
    pub(crate) development: u16,
    pub(crate) skill_score: i32,
}

pub(crate) enum Preview {
    General(EventData, Credits),
    Tucker(Box<IslandGame>),
}

pub(crate) struct Effect {
    story: u32,
    reward: Reward,
    weight: Option<u32>,
}

impl Effect {
    /// 只识别两边都已核实的塔克外出追加奖励。返回领取发展 Pt 的按钮位置及点数。
    pub(crate) fn outing_bonus_pair(groups: &[Vec<Self>], game: &IslandGame) -> Result<Option<(usize, u16)>> {
        let [left, right] = groups else {
            return Ok(None);
        };
        let ([a], [b]) = (left.as_slice(), right.as_slice()) else {
            return Ok(None);
        };
        if a.story != 400011111 || b.story != a.story {
            return Ok(None);
        }
        let points = |row: &Self| -> Result<Option<u16>> {
            match &row.reward {
                Reward::Tucker(number, None) => Ok(Some(game.outing_bonus(*number == 1)?)),
                Reward::Tucker(_, Some(gain)) | Reward::General(gain) => Ok(gain.outing_development()),
            }
        };
        Ok(match (points(a)?, points(b)?) {
            (Some(gain), Some(0)) if gain > 0 => Some((0, gain)),
            (Some(0), Some(gain)) if gain > 0 => Some((1, gain)),
            _ => None,
        })
    }

    /// 按按钮内的结果顺序比较结算效果。只有多结果会消耗抽签权重。
    pub(crate) fn same_results(left: &[Self], right: &[Self]) -> bool {
        left.len() == right.len()
            && left.iter().zip(right).all(|(a, b)| {
                a.story == b.story
                    && (left.len() == 1 || a.weight == b.weight)
                    && match (&a.reward, &b.reward) {
                        (Reward::General(x), Reward::General(y)) => x.same_settlement(y),
                        (Reward::Tucker(x, _), Reward::Tucker(y, _)) => x == y,
                        _ => false,
                    }
            })
    }

    pub(super) fn general(story: u32, gain: Gain) -> Self {
        Self {
            story,
            reward: Reward::General(gain),
            weight: None,
        }
    }

    pub(super) fn default_success_percent() -> Result<u32> {
        let percent = (StoryChoice::default_success_rate()? * 100.0).round();
        ensure!((1.0..=99.0).contains(&percent), "默认事件成功率无效");
        Ok(percent as u32)
    }

    // 仅供有明确成功、失败语义的两支使用。其它多结果仍按未知概率处理。
    pub(super) fn success_failure(story: u32, success: Gain, failure: Gain) -> Result<Vec<Self>> {
        if success.same_settlement(&failure) {
            return Ok(vec![Self::general(story, success)]);
        }
        let rate = Self::default_success_percent()?;
        Ok(vec![
            Self::weighted(story, Reward::General(success), Some(rate))?,
            Self::weighted(story, Reward::General(failure), Some(100 - rate))?,
        ])
    }

    pub(super) fn needs_weights(rows: &[Self]) -> bool {
        rows.len() == 2 && rows.iter().all(|row| row.weight.is_none())
    }

    // 预览行没有成功标记。逐项核对本地两支，不把服务器返回的第一行当成成功。
    pub(super) fn match_weights(rows: &mut [Self], model: &[Self]) -> bool {
        let [ok, failed] = model else {
            return false;
        };
        if !Self::needs_weights(rows) || ok.weight.is_none() || failed.weight.is_none() {
            return false;
        }
        let same = |a: &Self, b: &Self| Self::same_results(std::slice::from_ref(a), std::slice::from_ref(b));
        // 两次观测的成败顺序必须一致，否则同一随机数可能抽中相反结果。
        if same(&rows[0], failed) && same(&rows[1], ok) {
            rows.swap(0, 1);
        } else if !same(&rows[0], ok) || !same(&rows[1], failed) {
            return false;
        }
        rows[0].weight = ok.weight;
        rows[1].weight = failed.weight;
        true
    }

    pub(super) fn tucker(story: u32, number: u32) -> Self {
        Self {
            story,
            reward: Reward::Tucker(number, None),
            weight: None,
        }
    }

    fn weighted(story: u32, reward: Reward, weight: Option<u32>) -> Result<Self> {
        ensure!(weight != Some(0), "结果权重必须为正");
        Ok(Self { story, reward, weight })
    }

    pub(crate) fn weight(&self) -> Option<u32> {
        self.weight
    }

    /// 预览数值已含友人倍率时，仅在估值副本中禁用本剧情的额外乘算。
    pub(crate) fn preview_game<'a>(&self, game: &'a IslandGame) -> Cow<'a, IslandGame> {
        let mut source = Cow::Borrowed(game);
        if let Reward::General(gain) = &self.reward
            && gain.mask_friend_bonus
        {
            source.to_mut().friend_event_ids.remove(&self.story);
        }
        source
    }

    pub(super) fn apply(&self, game: &mut IslandGame, rng: &mut impl Rng) -> Result<()> {
        match &self.reward {
            Reward::General(gain) => gain.apply(self.story, game, rng),
            Reward::Tucker(number, _) => game.tucker_choice(self.story, *number),
        }
    }

    pub(crate) fn preview(&self, game: &IslandGame) -> Result<(Preview, EventOutcome)> {
        match &self.reward {
            Reward::General(gain) => gain.preview(self.story, game),
            Reward::Tucker(number, observed) => {
                let mut next = game.clone();
                next.tucker_choice(self.story, *number)?;
                let effects = if let Some(gain) = observed {
                    gain.preview(self.story, game)?.1
                } else {
                    vec![match self.story {
                        809049004 => EventGain::TuckerUnlock(*number == 1),
                        809049013 => EventGain::TuckerThird((*number == 1).then_some(next.uma.vital - game.uma.vital)),
                        _ => EventGain::TuckerBonus(
                            next.eval_state().points - game.eval_state().points,
                            next.uma.skill_pt - game.uma.skill_pt,
                        ),
                    }]
                };
                Ok((Preview::Tucker(Box::new(next)), effects))
            }
        }
    }
}

impl EventInput {
    pub(super) fn preview(&self, game: &IslandGame, rows: &[RewardRow], number: u32) -> Result<Vec<Effect>> {
        let mut effects = Vec::new();
        for row in rows.iter().filter(|r| r.select_index == number) {
            let mut gain = Gain {
                mask_friend_bonus: game.friend_event_ids.contains(&self.story_id),
                ..Default::default()
            };
            ensure!(!row.gain_param_array.is_empty(), "奖励预览为空");
            for p in &row.gain_param_array {
                gain.apply_param(p, self.support_card_id, self.last_command_id, &self.learned, game)?;
            }
            ensure!(gain.unlock == (self.story_id == 809049004), "塔克解锁奖励与剧情不符");
            let reward = if gain.matches_tucker(game, self.story_id, number)? {
                Reward::Tucker(number, Some(gain))
            } else {
                Reward::General(gain)
            };
            effects.push(Effect::weighted(self.story_id, reward, row.prob)?);
        }
        if let Some(first) = effects.first()
            && effects.iter().all(|r| r.reward == first.reward)
        {
            effects.truncate(1);
        }
        ensure!(!effects.is_empty(), "选项 {number} 缺少奖励预览");
        Ok(effects)
    }
}

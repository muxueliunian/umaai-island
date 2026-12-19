//! 将稳定决策点的观测写入可推演局面，历史奖励不再入账。

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use umasim::game::{FriendOutState, PersonType};

use super::RestoreError;
use crate::data::Facilities;
use crate::game::schedule;
use crate::{Aptitudes, IslandGame, LearnedSkills, PanelContext, PanelInput, PanelSeat, Stage};

/// 两名工作人员的实际牵绊。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bonds {
    /// 理事长。
    pub yayoi: u8,
    /// 记者。
    pub reporter: u8,
}

/// 工作人员的普通训练位置，空值表示缺席。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Positions {
    /// 理事长的零基位置。
    pub yayoi: Option<u8>,
    /// 记者的零基位置。
    pub reporter: Option<u8>,
}

/// 一项已有技能灵感。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillTip {
    /// 技能组号。
    pub group_id: u32,
    /// 技能稀有度。
    pub rarity: u8,
    /// 实际等级。
    pub level: u8,
}

/// 行动或建设规划前的角色和人员快照。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateInput {
    /// 游戏回合 1 至 78。
    pub turn: u8,
    /// 只接受 displayed。
    pub value_scale: String,
    /// 五维显示值。
    pub five_status: [i32; 5],
    /// 五维上限显示值。
    pub five_status_limit: [i32; 5],
    /// 当前体力。
    pub vital: i32,
    /// 当前体力上限。
    pub max_vital: i32,
    /// 干劲 1 至 5。
    pub motivation: i32,
    /// 尚可使用的技能 Pt。
    pub skill_pt: i32,
    /// 已经花费的技能 Pt。
    pub skill_pt_spent: i32,
    /// 已学技能分。
    pub skill_score: i32,
    /// 服务端实际累计粉丝。
    pub fans: u32,
    /// 全部角色状态编号。
    pub chara_effects: Vec<u32>,
    /// 含评价及合宿影响的当日有效训练等级。
    pub training_levels: [u8; 5],
    /// 合宿期间仍保留的常态训练等级。
    pub ordinary_levels: Option<[u8; 5]>,
    /// 非合宿五训成功次数。
    pub train_click_counts: Option<[u32; 5]>,
    /// 六槽牵绊。
    pub bonds: [u8; 6],
    /// 工作人员牵绊。
    pub noncard_bonds: Bonds,
    /// 工作人员位置。
    pub noncard_positions: Positions,
    /// 编组外 PJ 总人数，包括当日未出现者。
    pub pj_total: u8,
    /// 支援卡灵感标记。
    pub hints: [bool; 6],
    /// 五种训练及海之家的在场卡槽和 PJ 人数。
    pub seats: [PanelSeat; 6],
    /// 106 型友情叠层。
    pub friend_counts: Option<[u8; 6]>,
    /// 团体情热状态。
    pub group_buff_active: Option<bool>,
    /// 已学速度、加速、回复技能数。
    pub learned_skills: [u16; 3],
    /// 已领取的灵感账本。
    pub skill_tips: Vec<SkillTip>,
    /// 实际适性。
    pub race_aptitudes: Aptitudes,
}

pub use crate::game::events::TuckerEffect;

/// 已结算的塔克事件，按实际顺序保留。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TuckerEvent {
    /// 事件回合。
    pub turn: u8,
    /// 协议事件号。
    pub event_id: u32,
    /// 剧情号。
    pub story_id: u32,
    /// 有选择时为一基分支号。
    pub choice: Option<u8>,
}

/// 仅编入 R 或 SSR 塔克时需要的进度。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuckerInput {
    /// 零基卡槽。
    pub card_slot: u8,
    /// 0 未遇、1 已遇、2 已解锁、3 离场。
    pub stage: u8,
    /// 已完成外出段数 0 至 5。
    pub outgoing_used: u8,
    /// 事件历史是否从开局连续记录。
    pub history_complete: bool,
    /// 已发生的事件。
    pub events_seen: Vec<TuckerEvent>,
    /// 当日效果，合宿和目标赛时清零。
    pub active: Option<TuckerEffect>,
    /// 次日待生效效果。
    pub next: Option<TuckerEffect>,
}

impl IslandGame {
    pub(super) fn install_tucker(&mut self, input: &TuckerInput, warnings: &mut Vec<String>) -> Result<()> {
        let day = self.day()?;
        let slot = usize::from(input.card_slot);
        let card = self.deck.get(slot).context("塔克槽位越界")?;
        ensure!(
            card.data.chara_id == 9049 && Some(card.card_id) == self.friend.card_id,
            "塔克槽位与实际编组冲突"
        );
        let phase = match input.stage {
            0 => FriendOutState::UnClicked,
            1 => FriendOutState::BeforeUnlock,
            2 => FriendOutState::AfterUnlock,
            3 => FriendOutState::Away,
            _ => bail!("塔克阶段越界"),
        };
        ensure!(
            input.outgoing_used <= 5 && (input.stage >= 2 || input.outgoing_used == 0),
            "塔克外出进度冲突"
        );
        if phase == FriendOutState::Away {
            ensure!(
                !self
                    .distribution
                    .iter()
                    .any(|row| row.contains(&i32::from(input.card_slot)))
                    && !self.house.contains(&slot),
                "离场塔克仍出现在训练格或海之家"
            );
        }
        self.base.friend.out_state = phase;
        self.base.friend.out_used[..usize::from(input.outgoing_used)].fill(true);
        let mut previous = 1;
        for event in &input.events_seen {
            ensure!(
                (previous..=day).contains(&event.turn) && event.event_id > 0 && event.story_id / 1000 == 809049,
                "塔克历史含无效日期或剧情号"
            );
            previous = event.turn;
            let count = self.base.events.entry(event.story_id).or_default();
            *count = count.checked_add(1).context("塔克事件计数溢出")?;
        }
        if !input.history_complete {
            warnings.push("塔克历史不完整，按已知阶段、外出段数和临时效果续搜".into());
        }
        let active = input.active.as_ref().context("缺少塔克当日效果")?;
        let next = input.next.as_ref().context("缺少塔克次日效果")?;
        if schedule::camp(day) || (self.stage == Stage::Train && self.target_today(day)?) {
            ensure!(*active == TuckerEffect::default(), "合宿或目标赛日的塔克当日效果应为零");
        }
        if self.stage == Stage::Train || day == 3 {
            ensure!(*next == TuckerEffect::default(), "行动前不能预知行动后的塔克效果");
        }
        self.tucker.install_effects(active, next);
        Ok(())
    }
}

fn raw_floor(mut values: [i32; 5]) -> Result<[i32; 5]> {
    for value in &mut values {
        ensure!(*value >= 0, "显示五维不能为负");
        *value = value.checked_add((*value - 1200).max(0)).context("五维展开溢出")?;
    }
    Ok(values)
}

impl IslandGame {
    pub(super) fn check_online_deck(
        &self,
        input: &StateInput,
        tucker: Option<&TuckerInput>,
        warnings: &mut Vec<String>,
    ) -> Result<(), RestoreError> {
        if self.friend.card_id.is_some() && tucker.is_none() {
            return Err(RestoreError::Incomplete("编入塔克但缺少 tucker 状态"));
        }
        if let Some(tucker) = tucker
            && (tucker.active.is_none() || tucker.next.is_none())
        {
            return Err(RestoreError::Incomplete("塔克 active 或 next 未知"));
        }
        let groups = self
            .persons
            .iter()
            .filter(|p| p.person_type == PersonType::TeamCard)
            .count();
        if groups != 0 && input.group_buff_active.is_none() {
            return Err(RestoreError::Incomplete("团体卡缺少 group_buff_active"));
        }
        if groups > 1 {
            return Err(RestoreError::Unsupported(anyhow::anyhow!(
                "单一情热标记无法表示多张团体卡"
            )));
        }
        if groups == 1 {
            warnings.push("团体情热仅使用当日标记，后续持续时间与触发未知".into());
        }
        if input.friend_counts.is_none()
            && self
                .deck
                .iter()
                .enumerate()
                .any(|(i, c)| self.tracks_friend_training(i, c))
        {
            return Err(RestoreError::Incomplete("已解锁 106 型固有，缺少 friend_counts"));
        }
        Ok(())
    }
}

impl IslandGame {
    fn restore_levels(&mut self, input: &StateInput, warnings: &mut Vec<String>) -> Result<()> {
        let camp = schedule::camp(input.turn);
        let ordinary = input.ordinary_levels.or((!camp).then_some(input.training_levels));
        if !camp {
            ensure!(ordinary == Some(input.training_levels), "非合宿的有效与普通等级不一致");
        }
        if let Some(counts) = input.train_click_counts {
            let past = input.turn - u8::from(self.stage == Stage::Train || input.turn == 3);
            ensure!(
                counts.iter().map(|&v| u64::from(v)).sum::<u64>() <= u64::from(past),
                "训练成功次数超过已行动日数"
            );
            self.base.train_level_count = counts.map(|n| n as i32);
        } else {
            let levels = ordinary.unwrap_or([5; 5]);
            self.base.train_level_count = levels.map(|v| 4 * i32::from(v.saturating_sub(1 + self.review_levels)));
            warnings.push("train_click_counts 未知，按普通等级下界恢复，余数取零".into());
        }
        if let Some(levels) = ordinary {
            for (slot, level) in levels.into_iter().enumerate() {
                ensure!(
                    self.ordinary_level(slot) == usize::from(level),
                    "第 {} 项普通训练等级与累计进度冲突",
                    slot + 1
                );
            }
        }
        Ok(())
    }

    fn restore_staff(&mut self, input: &StateInput) -> Result<()> {
        let exposures = [
            (input.noncard_bonds.yayoi, input.noncard_positions.yayoi),
            (input.noncard_bonds.reporter, input.noncard_positions.reporter),
        ];
        for (i, (bond, position)) in exposures.into_iter().enumerate() {
            ensure!(bond <= 100, "工作人员牵绊越界");
            let index = self.base.deck.len() + i;
            self.persons.get_mut(index).context("缺少工作人员")?.friendship = i32::from(bond);
            if let Some(slot) = position {
                let row = self
                    .base
                    .distribution
                    .get_mut(usize::from(slot))
                    .context("工作人员位置越界")?;
                ensure!(row.len() < 5, "含工作人员的训练格超过五人");
                row.push(i32::try_from(index)?);
            }
        }
        Ok(())
    }

    pub(super) fn install_state(&mut self, input: &StateInput, warnings: &mut Vec<String>) -> Result<PanelInput> {
        ensure!(input.value_scale == "displayed", "仅接受 displayed 显示值");
        ensure!((1..=5).contains(&input.motivation), "干劲越界");
        ensure!(
            input.max_vital > 0 && (0..=input.max_vital).contains(&input.vital),
            "体力越界"
        );
        ensure!(
            input.skill_pt >= 0 && input.skill_pt_spent >= 0 && input.skill_score >= 0,
            "技能数据不能为负"
        );
        self.restore_conditions(&input.chara_effects, warnings)?;
        let uma = &mut self.base.uma;
        uma.five_status = raw_floor(input.five_status)?;
        uma.five_status_limit = raw_floor(input.five_status_limit)?;
        for (n, cap) in uma.five_status.into_iter().zip(uma.five_status_limit) {
            ensure!(n <= cap && cap > 0, "五维或上限无效");
        }
        uma.vital = input.vital;
        uma.max_vital = input.max_vital;
        uma.motivation = input.motivation;
        uma.skill_pt = input.skill_pt;
        uma.skill_score = input.skill_score;
        if input.skill_pt_spent > 0 && input.skill_score == 0 {
            warnings.push("已消耗技能 Pt 但 skill_score 为零，未计入已学技能得分".into());
        }
        for tip in &input.skill_tips {
            ensure!(
                (1..=5).contains(&tip.level) && self.hints.level(tip.group_id, tip.rarity) == 0,
                "灵感等级越界或条目重复"
            );
            self.add_skill_hint(tip.group_id, tip.rarity, tip.level)?;
        }
        self.fans = Some(input.fans);
        let [speed, accel, recover] = input.learned_skills;
        self.set_learned_skills(LearnedSkills::new(speed, accel, recover));
        let context = PanelContext {
            training_levels: input.training_levels,
            bonds: input.bonds,
            friend_counts: input.friend_counts.unwrap_or_default(),
            learned_skills: input.learned_skills,
            trainer_bias: self.trainer_bias(),
            group_buff_active: input.group_buff_active,
            hints: input.hints,
            seats: input.seats.clone(),
        };
        let total = if input.turn < 3 {
            0
        } else {
            5 + u8::from(self.friend.card_id.is_some()) + 3 * self.review_levels
        };
        ensure!(input.pj_total == total, "编组外 PJ 人数应为 {total}");
        let facilities = self.built()?;
        context.validate(input.turn, facilities[5] != Facilities::INITIAL[5])?;
        self.restore_levels(input, warnings)?;
        self.set_panel_roster(&context, Some(input.pj_total))?;
        self.restore_staff(input)?;
        Ok(PanelInput {
            turn: input.turn,
            five_status: self.uma.five_status,
            five_status_limit: self.uma.five_status_limit,
            vital: input.vital,
            max_vital: input.max_vital,
            motivation: input.motivation,
            fans: input.fans,
            facilities,
            tickets: self.progress()?.resources().tickets,
            last_result: self.progress()?.last_result(),
            context,
        })
    }
}

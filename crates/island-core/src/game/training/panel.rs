//! 只读实录复算。只接收行动前条件，不接收展示收益、行动结果或随机数。

use anyhow::{Result, ensure};
use serde::Deserialize;
use umasim::game::{Game, PersonType};

use super::{Action, IslandGame, LearnedSkills, TrainingPreview, schedule};
use crate::data::Facilities;

/// 实录中一格的参训人员。理事长和记者不参与面板数值计算。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSeat {
    /// 支援卡零基槽号，同格不能重复。
    pub cards: Vec<usize>,
    /// 同格额外 PJ 人数。
    pub pj: u8,
}

/// 同一行动前面板共用的训练条件，所有数组均按卡组或五训的原始顺序。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelContext {
    /// 计入评价加成后的五项有效训练等级，岛合宿均为 5。
    pub training_levels: [u8; 5],
    /// 六张支援卡的牵绊，范围 0–100。
    pub bonds: [u8; 6],
    /// 各卡已累计的友情训练固有层数，范围 0–5。
    pub friend_counts: [u8; 6],
    /// 已学速度、加速、回复技能数。
    pub learned_skills: [u16; 3],
    /// 练习状态与超级小溪专属状态合计的失败率偏移，单位为百分点。
    pub trainer_bias: i8,
    /// 团体效果当前是否生效。编入团体卡时必填，其余卡组只能省略或填 false。
    #[serde(default, deserialize_with = "group_buff")]
    pub group_buff_active: Option<bool>,
    /// 各支援卡的灵感标记。
    pub hints: [bool; 6],
    /// 按速、耐、力、根、智、海之家排列的人员分布。
    pub seats: [PanelSeat; 6],
}

// 键缺失由 serde 的 default 处理。显式提供时只接受布尔值。
fn group_buff<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(deserializer).map(Some)
}

/// 一个行动日前置条件的值副本，不含可续跑的建设计划、事件队列或已观测收益。
#[derive(Debug, Clone)]
pub struct PanelInput {
    /// 游戏回合，取 1–78。
    pub turn: u8,
    /// 行动前的五维原值，1200 以上尚未折半。
    pub five_status: [i32; 5],
    /// 五维原值上限。
    pub five_status_limit: [i32; 5],
    /// 当前体力。
    pub vital: i32,
    /// 体力上限。
    pub max_vital: i32,
    /// 干劲 1–5。
    pub motivation: i32,
    /// 当前累计粉丝数。
    pub fans: u32,
    /// 五种训练设施与海之家的已建成状态编号。
    pub facilities: [u16; 6],
    /// 实有岛训券。
    pub tickets: u8,
    /// 最近已生效评价的期次和档位，首次评价前为空。
    pub last_result: Option<(u8, u8)>,
    /// 训练等级、人员与固有条件。
    pub context: PanelContext,
}

impl PanelInput {
    fn command(&self, id: u16) -> Result<Action> {
        if id == 3101 {
            ensure!(schedule::island_day(self.turn) && self.tickets > 0, "当日不能用券");
            return Ok(Action::IslandTrain);
        }
        for slot in 0..5 {
            let action = Action::Train(slot);
            if action.command_id(self.turn)? == Some(id) {
                return Ok(action);
            }
        }
        anyhow::bail!("T{} 没有训练指令 {id}", self.turn)
    }

    fn validate(&self) -> Result<()> {
        ensure!((1..=78).contains(&self.turn), "训练回合越界");
        ensure!(self.tickets <= 3, "岛训券数越界");
        ensure!((1..=5).contains(&self.motivation), "干劲越界");
        ensure!(
            self.max_vital > 0 && (0..=self.max_vital).contains(&self.vital),
            "体力越界"
        );
        for (value, limit) in self.five_status.into_iter().zip(self.five_status_limit) {
            ensure!((0..=limit).contains(&value), "五维原值或上限越界");
        }
        let period = ((self.turn - 1) / 12).min(5);
        ensure!(
            self.last_result.map(|r| r.0) == (period > 0).then_some(period),
            "上期评价与行动日不符"
        );
        self.context
            .validate(self.turn, self.facilities[5] != Facilities::INITIAL[5])
    }
}

impl PanelContext {
    pub(in crate::game) fn validate(&self, day: u8, house: bool) -> Result<()> {
        ensure!(
            matches!(self.trainer_bias, -7 | -5 | -4 | -3 | -2 | 0 | 2 | 4),
            "练习状态修正越界"
        );
        ensure!(self.bonds.iter().all(|&b| b <= 100), "牵绊越界");
        ensure!(
            self.training_levels.iter().all(|n| (1..=5).contains(n))
                && (!schedule::camp(day) || self.training_levels == [5; 5]),
            "有效训练等级与训练模式不符"
        );
        for (location, seat) in self.seats.iter().enumerate() {
            let count = seat.cards.len() + usize::from(seat.pj);
            ensure!(count <= 5, "第 {} 格超过五人", location + 1);
            ensure!(location < 5 || house || count == 0, "海之家未建成却有人员");
            for (index, &slot) in seat.cards.iter().enumerate() {
                ensure!(
                    slot < 6 && !seat.cards[..index].contains(&slot),
                    "支援卡槽越界或同格重复"
                );
            }
        }
        Ok(())
    }
}

impl IslandGame {
    // 只在局面内部建立临时副本。传入的面板既不持有局面，也不参与状态推进。
    fn panel_copy(&self, input: &PanelInput) -> Result<Self> {
        input.validate()?;
        ensure!(self.base.deck.len() == 6, "实录面板需要六张支援卡");
        let mut game = self.clone();
        game.progress_mut()?
            .set_panel_effects(&self.data, input.facilities, input.last_result)?;
        game.base.turn = i32::from(input.turn - 1);
        game.fans = Some(input.fans);
        let uma = &mut game.base.uma;
        uma.five_status = input.five_status;
        uma.five_status_limit = input.five_status_limit;
        uma.vital = input.vital;
        uma.max_vital = input.max_vital;
        uma.motivation = input.motivation;
        let context = &input.context;
        game.base.train_level_count = context.training_levels.map(|n| i32::from(n - 1) * 4);
        game.review_levels = 0;
        let [speed, acceleration, recovery] = context.learned_skills;
        game.set_learned_skills(LearnedSkills::new(speed, acceleration, recovery));
        game.set_panel_roster(context, None)?;
        Ok(game)
    }

    pub(in crate::game) fn set_panel_roster(&mut self, context: &PanelContext, pj_total: Option<u8>) -> Result<()> {
        for (slot, (card, count)) in self.base.deck.iter().zip(context.friend_counts).enumerate() {
            ensure!(
                count == 0 || (count <= 5 && self.tracks_friend_training(slot, card)),
                "支援卡 {} 不能持有 {count} 层友情训练固有",
                card.card_id
            );
        }
        self.support_history.friend_counts = context.friend_counts;
        // 先恢复卡面牵绊，人头初始化从同一份卡面取值。
        for (card, bond) in self.base.deck.iter_mut().zip(context.bonds) {
            card.friendship = i32::from(bond);
        }
        self.initialize_roster()?;
        let has_group = self.persons.iter().any(|p| p.person_type == PersonType::TeamCard);
        ensure!(!has_group || context.group_buff_active.is_some(), "缺少团体效果状态");
        let active = context.group_buff_active == Some(true);
        ensure!(has_group || !active, "无团体卡不能启用团体效果");
        self.base.friend.group_buff_turn = u32::from(active);
        self.reset_distribution();
        for (person, hint) in self.persons.iter_mut().zip(context.hints) {
            person.is_hint = hint;
        }
        // 额外 PJ 只影响人数。海之家可复用未建设施所在格的人，但不能复用室外参训者。
        let first = self.persons.len();
        let outside: usize = context.seats[..5].iter().map(|s| usize::from(s.pj)).sum();
        let total = pj_total.map_or(outside + usize::from(context.seats[5].pj), usize::from);
        ensure!(outside <= total, "五训 PJ 人数超过名册");
        self.add_project_members(total);
        let built = self.built()?;
        let mut offset = first;
        let mut indoor = Vec::new();
        for (location, seat) in context.seats.iter().enumerate() {
            let mut indices = seat.cards.clone();
            if location == 5 {
                indoor.extend(offset..self.persons.len());
                let count = usize::from(seat.pj);
                ensure!(count <= indoor.len(), "海之家 PJ 人数超过可用名册");
                indices.extend_from_slice(&indoor[..count]);
                self.house = indices;
            } else {
                let end = offset + usize::from(seat.pj);
                indices.extend(offset..end);
                if built[location] == Facilities::INITIAL[location] {
                    indoor.extend(offset..end);
                }
                offset = end;
                self.base.distribution[location] = indices.into_iter().map(|i| i as i32).collect();
            }
        }
        Ok(())
    }

    /// 只校验行动日前置条件与本局卡组、服别是否相符，无需提供训练指令或展示收益。
    pub fn validate_panel_input(&self, input: &PanelInput) -> Result<()> {
        self.panel_copy(input).map(|_| ())
    }

    /// 按本局衣装、卡组及服别，在临时副本上复算指定指令的成功面板。
    ///
    /// 调用方提供已展示的指令。只校验训练模式和用券条件，不推断未记录的目标分支或主页限制。
    /// 返回的两层展示增量可逐项相加，原局面和随机流保持不变。
    pub fn panel_preview(&self, input: &PanelInput, command_id: u16) -> Result<TrainingPreview> {
        let game = self.panel_copy(input)?;
        let action = input.command(command_id)?;
        // 实录只有合计值，无法反推各组状态。直接使用该值，不再叠加副本上的角色状态。
        Ok(game
            .calculate_with_bias(&action, input.context.trainer_bias)?
            .into_preview(input.five_status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::test_game;

    fn fixture(first: u32) -> Result<(IslandGame, PanelInput)> {
        let template = test_game()?;
        let game = IslandGame::newgame(
            105202,
            &[first, 302574, 302064, 301614, 301474, 301354],
            template.base.inherit.clone(),
            &template.base.race_grades,
            template.data.clone(),
        )?;
        let input = PanelInput {
            turn: 7,
            five_status: [200; 5],
            five_status_limit: [2000; 5],
            vital: 100,
            max_vital: 100,
            motivation: 5,
            fans: 0,
            facilities: [10100, 10200, 10300, 10400, 10500, 10610],
            tickets: 1,
            last_result: None,
            context: PanelContext {
                training_levels: [1; 5],
                bonds: [30, 25, 35, 30, 30, 20],
                friend_counts: [0; 6],
                learned_skills: [0; 3],
                trainer_bias: 0,
                group_buff_active: None,
                hints: [false; 6],
                seats: std::array::from_fn(|_| PanelSeat { cards: vec![], pj: 0 }),
            },
        };
        Ok((game, input))
    }

    #[test]
    fn island_panel_matches_independent_house_reference_and_does_not_mutate() -> Result<()> {
        // mee1080/umasim 训练算例，105202 + 塔克组第 28 行。海之家五人，无屋外参训。
        let (game, mut input) = fixture(302424)?;
        input.context.seats[5].cards = vec![1, 2, 3, 4, 5];
        let before = game.clone();
        let actual = game.panel_preview(&input, 3101)?;
        assert_eq!(actual.lower, [14, 9, 10, 7, 13, 20]);
        assert_eq!(actual.upper, [0, 0, 0, 0, 0, 1]);
        assert_eq!((actual.development, actual.failure_rate), (75, 0));
        assert_eq!(game, before);
        Ok(())
    }

    #[test]
    fn island_layers_use_the_panel_status_even_at_odd_limits() -> Result<()> {
        let (game, mut input) = fixture(302424)?;
        input.context.seats[5].cards = vec![1, 2, 3, 4, 5];
        input.five_status = [1199, 1201, 2737, i32::MAX, 1200];
        input.five_status_limit = [2000, 1201, 2737, i32::MAX, 1203];
        let preview = game.panel_preview(&input, 3101)?;
        // 速跨 1200，耐力根在奇数上限归偶，智封顶。技能 Pt 不折半。
        assert_eq!(preview.raw_gain, [13, -1, -1, -1, 2, 21]);
        assert_eq!(preview.lower, [7, 0, 0, 0, 1, 20]);
        assert_eq!(preview.upper, [0, 0, 0, 0, 0, 1]);
        Ok(())
    }

    #[test]
    fn panel_roster_replaces_prior_members_and_uses_current_bonds() -> Result<()> {
        let (mut game, mut input) = fixture(300914)?;
        let initial = game.persons.len();
        game.add_project_members(6);
        game.house = vec![0, 1];
        input.context.seats[4].cards.push(0);
        input.context.seats[4].pj = 2;
        input.context.bonds[0] = 80;
        input.context.hints[0] = true;
        let original = game.clone();
        let copy = game.panel_copy(&input)?;
        assert_eq!(copy.persons.len(), initial + 2);
        assert!(copy.house.is_empty());
        let first_pj = i32::try_from(initial)?;
        assert_eq!(copy.base.distribution[4], [0, first_pj, first_pj + 1]);
        assert!(copy.persons[0].is_hint);
        assert_eq!((copy.persons[0].friendship, copy.base.deck[0].friendship), (80, 80));
        let trained = game.panel_preview(&input, 106)?;
        assert_eq!(trained.development, 93);
        input.context.bonds[0] = 79;
        assert_eq!(game.panel_preview(&input, 106)?.development, 78);
        assert_eq!(game, original);
        Ok(())
    }

    #[test]
    fn optional_group_flag_distinguishes_an_absent_key_from_null() -> Result<()> {
        let mut context = serde_json::json!({
            "training_levels": [1,1,1,1,1],
            "bonds": [0,0,0,0,0,0],
            "hints": [false,false,false,false,false,false],
            "friend_counts": [0,0,0,0,0,0],
            "learned_skills": [0,0,0],
            "trainer_bias": 0,
            "seats": vec![serde_json::json!({"cards": [], "pj": 0}); 6]
        });
        let read = |value| serde_json::from_value::<PanelContext>(value);
        assert_eq!(read(context.clone())?.group_buff_active, None);
        context["group_buff_active"] = false.into();
        assert_eq!(read(context.clone())?.group_buff_active, Some(false));
        context["group_buff_active"] = serde_json::Value::Null;
        assert!(read(context).is_err());
        Ok(())
    }

    #[test]
    fn only_unlocked_friendship_stacks_are_valid_without_measured_panels() -> Result<()> {
        let (game, mut input) = fixture(300914)?;
        let before = game.clone();
        input.context.friend_counts[0] = 5;
        game.validate_panel_input(&input)?;
        input.context.friend_counts[0] = 6;
        assert!(game.validate_panel_input(&input).is_err());
        input.context.friend_counts[0] = 0;
        input.context.friend_counts[1] = 1;
        assert!(game.validate_panel_input(&input).is_err());
        input.turn = 0;
        assert!(game.validate_panel_input(&input).is_err());
        assert_eq!(game, before);
        Ok(())
    }

    #[test]
    fn team_card_requires_an_explicit_current_buff() -> Result<()> {
        let (game, mut input) = fixture(301374)?;
        input.context.seats[0].cards.push(0);
        input.context.bonds[0] = 100;
        assert!(game.panel_preview(&input, 101).is_err());
        input.context.group_buff_active = Some(false);
        let inactive = game.panel_preview(&input, 101)?;
        input.context.group_buff_active = Some(true);
        let active = game.panel_preview(&input, 101)?;
        assert!(active.lower[0] > inactive.lower[0]);
        assert_eq!((inactive.development, active.development), (66, 79));
        Ok(())
    }

    #[test]
    fn recorded_bias_is_the_total_across_both_groups() -> Result<()> {
        let (mut game, mut input) = fixture(302424)?;
        input.vital = 30;
        game.restore_conditions(&[12], &mut Vec::new())?;
        for bias in -8..=5 {
            input.context.trainer_bias = bias;
            if [-7, -5, -4, -3, -2, 0, 2, 4].contains(&bias) {
                assert_eq!(game.panel_preview(&input, 101)?.failure_rate, (39 + bias) as u8);
                assert_eq!(game.panel_preview(&input, 3101)?.failure_rate, 0);
            } else {
                assert!(game.validate_panel_input(&input).is_err());
            }
        }
        assert_eq!(game.trainer_bias(), 2);
        Ok(())
    }

    #[test]
    fn camp_and_panel_boundaries_are_checked_without_running_a_turn() -> Result<()> {
        let (game, mut input) = fixture(302424)?;
        input.tickets = 0;
        assert!(game.panel_preview(&input, 3101).is_err());
        assert!(game.panel_preview(&input, 3601).is_err());
        input.turn = 37;
        input.context.training_levels = [5; 5];
        assert!(game.panel_preview(&input, 3601).is_err());
        input.last_result = Some((3, 2));
        assert!(game.panel_preview(&input, 101).is_err());
        let preview = game.panel_preview(&input, 3601)?;
        input.context.trainer_bias = 2;
        assert_eq!(game.panel_preview(&input, 3601)?.failure_rate, preview.failure_rate + 2);
        input.context.seats[0].cards = vec![0, 0];
        assert!(game.panel_preview(&input, 3601).is_err());
        input.context.seats[0].cards = vec![6];
        assert!(game.panel_preview(&input, 3601).is_err());
        input.turn = 0;
        assert!(game.panel_preview(&input, 101).is_err());
        Ok(())
    }
}

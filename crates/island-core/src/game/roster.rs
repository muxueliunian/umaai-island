//! 五项训练共用引擎人头。海之家只保存本回合分配到屋内的人头下标。

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use rand::seq::{IndexedRandom, SliceRandom};
use umaai_core::Data;
use umasim::game::base::BasePerson;
use umasim::game::{Game, PersonType};

use super::{Action, IslandGame, schedule};
use crate::data::Facilities;

// 人员落位和标记是行动前已经揭示的随机结果。这里没有可覆盖累计属性或牵绊的字段。
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Placement {
    outside: [Vec<i32>; 5],
    house: Vec<usize>,
    marked: Vec<usize>,
}

impl IslandGame {
    fn install_placement(&mut self, placement: &Placement, built: &[u16; 6]) -> Result<()> {
        let mut seen = vec![false; self.persons.len()];
        for row in &placement.outside {
            ensure!(row.len() <= 5, "训练位置超过五人");
            for &slot in row {
                let i = usize::try_from(slot).context("训练人头为负数")?;
                let used = seen.get_mut(i).context("训练人头越界")?;
                ensure!(self.person_is_available(i), "训练人头 {i} 尚未出场");
                ensure!(!*used, "连续回放不接受重复落位");
                *used = true;
            }
        }
        ensure!(placement.house.len() <= 5, "海之家超过五人");
        ensure!(
            placement.house.is_empty() || built[5] != Facilities::INITIAL[5],
            "海之家尚未建成"
        );
        self.house.clear();
        self.base.distribution = placement.outside.to_vec();
        let outside = self.positions(built, None)?;
        for (i, &slot) in placement.house.iter().enumerate() {
            let person = self.persons.get(slot).context("海之家人头越界")?;
            ensure!(
                (person.card_id.is_some() || person.person_type == PersonType::Npc)
                    && self.person_is_available(slot)
                    && outside[slot].is_none()
                    && !placement.house[..i].contains(&slot),
                "海之家成员重复或不符合条件"
            );
        }
        self.house.clone_from(&placement.house);
        for person in &mut self.persons {
            person.is_hint = false;
        }
        for &slot in &placement.marked {
            let person = self.persons.get_mut(slot).context("标记人头越界")?;
            ensure!(
                person.person_type == PersonType::Card
                    && !person.is_hint
                    && (seen[slot] || placement.house.contains(&slot)),
                "不合法的灵感标记"
            );
            person.is_hint = true;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Support {
    slot: usize,
    train: Option<usize>,
    shining: bool,
}

/// 一次行动的参训者和灵感标记，均按行动前的状态确定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Participants {
    island: bool,
    supports: Vec<Support>,
    outside_pj: u8,
    inside_pj: u8,
    social: Vec<usize>,
    hints: Vec<usize>,
    collect_all: bool,
}

impl Participants {
    /// 卡组槽位及所在训练格。屋内支援没有对应的训练格。
    pub(super) fn supports(&self) -> impl Iterator<Item = (usize, Option<usize>)> + '_ {
        self.supports.iter().map(|s| (s.slot, s.train))
    }

    /// 本次实际参训的支援总数，包含参训的塔克。
    pub(super) fn support_count(&self) -> u8 {
        self.supports.len() as u8
    }

    /// 海之家中的参训支援数。
    pub(super) fn inside_supports(&self) -> u8 {
        self.supports.iter().filter(|s| s.train.is_none()).count() as u8
    }

    /// 五项训练格中的参训支援数。
    pub(super) fn outside_supports(&self) -> u8 {
        self.support_count() - self.inside_supports()
    }

    /// 五项训练格中的额外 PJ 人数。
    pub(super) fn outside_pj(&self) -> u8 {
        self.outside_pj
    }

    /// 海之家中的额外 PJ 人数。
    pub(super) fn inside_pj(&self) -> u8 {
        self.inside_pj
    }

    /// 发展 Pt 计入屋内 PJ，排除理事长和记者。
    pub(super) fn count(&self) -> u8 {
        self.support_count() + self.outside_pj() + self.inside_pj()
    }

    /// 指定卡槽在本次行动中是否触发友情训练。
    pub(super) fn is_shining(&self, slot: usize) -> bool {
        self.supports.iter().any(|s| s.slot == slot && s.shining)
    }

    /// 本次触发友情训练的支援数，同格多张分别计入。
    pub(super) fn shining_count(&self) -> u8 {
        self.supports.iter().filter(|s| s.shining).count() as u8
    }

    /// 海之家按有友情的不同设施计数。
    pub(super) fn shining_facilities(&self) -> u8 {
        let mut active = [false; 5];
        for support in &self.supports {
            if support.shining
                && let Some(train) = support.train
            {
                active[train] = true;
            }
        }
        active.into_iter().filter(|&shining| shining).count() as u8
    }

    /// 本次指令中有灵感标记的普通卡槽位。
    pub(super) fn hints(&self) -> &[usize] {
        &self.hints
    }

    /// 是否发动本次指令中所有已标记的灵感。
    pub(super) fn all_hints(&self) -> bool {
        self.collect_all
    }

    // 已知抽签只缩小可选集，不得凭空加入未标记者，或跳过需要全领的成员。
    pub(super) fn select_observed(&mut self, slots: &[usize]) -> Result<()> {
        let count = if self.all_hints() {
            self.hints.len()
        } else {
            self.hints.len().min(1)
        };
        ensure!(
            slots.len() == count,
            "训练灵感领取数不符，应为 {count}，实际 {}",
            slots.len()
        );
        for (i, slot) in slots.iter().enumerate() {
            ensure!(
                self.hints.contains(slot) && !slots[..i].contains(slot),
                "训练灵感卡槽 {slot} 未标记或重复"
            );
        }
        self.hints = slots.to_vec();
        Ok(())
    }

    fn recipients(&self, rng: &mut impl Rng) -> Vec<usize> {
        if self.all_hints() || self.hints().len() <= 1 {
            return self.hints().to_vec();
        }
        // 离线沿用引擎从标记者中等概率选一人。实录只确认了领取人数。
        self.hints().choose(rng).copied().into_iter().collect()
    }
}

impl IslandGame {
    fn add_project_members(&mut self, count: usize) {
        for _ in 0..count {
            self.add_person(BasePerson {
                person_type: PersonType::Npc,
                train_type: -1,
                ..BasePerson::default()
            });
        }
    }

    // 台服 11 月有爱娇与 12 月无爱娇，工作人员同训和评价净增量相同。
    // 支援卡仍由通用底座处理。日服尚无有爱娇的对照，保留原有模型。
    fn add_staff_bond(&mut self, slot: usize, value: i32) -> Result<()> {
        let person = self.persons.get_mut(slot).context("工作人员槽位越界")?;
        ensure!(
            matches!(person.person_type, PersonType::Yayoi | PersonType::Reporter),
            "工作人员槽位与身份不符"
        );
        if self.taiwan_training {
            person.friendship = (person.friendship + value).min(100);
        } else {
            self.base.add_friendship(&mut self.persons, slot, value);
        }
        Ok(())
    }

    /// 大好评的理事长牵绊和第 2、4 期 PJ 增员在评价结果生效时结算。
    pub(super) fn review_roster(&mut self, period: u8, result: u8) -> Result<()> {
        if result == 2 {
            if let Some(index) = self.person_index_of_type(PersonType::Yayoi) {
                self.add_staff_bond(index, 5)?;
            }
            if matches!(period, 2 | 4) {
                self.add_project_members(3);
            }
        }
        Ok(())
    }

    /// 分配时按卡面及当前牵绊读取擅长率，再应用该擅长格的设施效果。
    pub(super) fn specialty_weight(&self, index: i32) -> f32 {
        let Some(card) = self.base.deck.get(index as usize) else {
            return 0.0;
        };
        let Some(&bonus) = self.specialty.get(card.card_type as usize) else {
            return 0.0;
        };
        let mut effect = card.calc_threshold_effect(&self.base.deck);
        // 这三张的导出面板已乘入 [101,80,19,40,0,0]。只在未生效时还原基础权重。
        // 两服五档均可整除，例如 Lv30 的 168 × 100 / 140 = 120。
        if matches!(card.card_id, 30128 | 30155 | 30171) && (card.friendship < 80 || !self.card_unlocked(card)) {
            let panel_weight = 100 + card.card_value().deyilv as i32;
            effect.deyilv = (panel_weight * 100 / 140 - 100) as f32;
        }
        if bonus != 0 {
            effect.add_effect_line(19, bonus);
        }
        let weight = 100.0 + f64::from(effect.deyilv);
        (weight * f64::from(self.tucker_specialty_bp(index as usize)) / 10_000.0 - 100.0) as f32
    }

    /// 建设状态生效后按回合固定流生成面板，预览和行动均复用该面板。
    #[cfg(test)]
    pub(super) fn prepare_roster(&mut self, rng: &mut impl Rng) -> Result<()> {
        self.prepare_panel(rng, None)
    }

    pub(super) fn prepare_panel(&mut self, rng: &mut impl Rng, observed: Option<&Placement>) -> Result<()> {
        let day = self.day()?;
        let built = self.built()?;
        let command = if schedule::camp(day) { 3601 } else { 101 };
        let effects = self.data.effects(&built, command, 0)?;
        if observed.is_none() {
            self.validate_placement()?;
        }
        self.specialty = effects.specialty;
        self.base.absent_rate_drop = effects.appearance;
        if day == 3 && self.person_index_of_type(PersonType::Npc).is_none() {
            self.add_project_members(6);
        }
        if let Some(placement) = observed {
            return self.install_placement(placement, &built);
        }
        self.draw_positions(rng)?;
        self.mark_hints(rng)?;
        self.seat_house(&built, rng)
    }

    /// 重置五格和灵感标记，按引擎顺序分配人员。额外 PJ 在落位前单独判定缺席。
    pub(super) fn distribute_roster(&mut self, rng: &mut impl Rng) -> Result<()> {
        self.validate_placement()?;
        self.draw_positions(rng)
    }

    // 只拦截需要生成新分布的路径。已有分布可以直接读取，不依赖落位概率。
    fn validate_placement(&self) -> Result<()> {
        for card in &self.base.deck {
            let id = card.card_id;
            if !matches!(id, 30160 | 30188) || !self.card_unlocked(card) {
                continue;
            }
            let (threshold, rule) = match (
                id,
                card.data.unique_effect_type,
                card.data.unique_effect_param.as_slice(),
            ) {
                (30160, 18, &[118, 1, threshold @ 60, 0, 0, 0]) => (threshold, "双位置的落位分布"),
                (30188, 19, &[119, 50, 1, threshold @ 60, 0, 0]) => (threshold, "编组出现率与缺席权重的换算"),
                _ => bail!("卡 {id} 的落位固有参数不匹配"),
            };
            ensure!(
                card.friendship < threshold,
                "卡 {id} 牵绊达到 {threshold}，{rule}尚未核实，无法生成训练分布"
            );
        }
        Ok(())
    }

    fn draw_positions(&mut self, rng: &mut impl Rng) -> Result<()> {
        self.reset_distribution();
        self.house.clear();
        for kind in [
            PersonType::Yayoi,
            PersonType::Reporter,
            PersonType::ScenarioCard,
            PersonType::OtherFriend,
            PersonType::TeamCard,
            PersonType::Card,
            PersonType::Npc,
        ] {
            for index in 0..self.persons.len() {
                if self.persons[index].person_type != kind || !self.person_is_available(index) {
                    continue;
                }
                let index = i32::try_from(index)?;
                self.distribute_person(index, true, rng)?;
            }
        }
        Ok(())
    }

    /// 每张普通卡独立抽取标记。五训缺席者仍可能在海之家参训。
    pub(super) fn mark_hints(&mut self, rng: &mut impl Rng) -> Result<()> {
        let built = self.built()?;
        let table = &self.data;
        let global = table.effects(&built, 101, 0)?.hint_percent;
        let mut rates = [global; 5];
        if schedule::camp(self.day()?) {
            for (train, rate) in rates.iter_mut().enumerate() {
                *rate = table.effects(&built, 3601 + train as u16, 0)?.hint_percent;
            }
        }
        let review = self.bonuses()?.map_or(0, |b| i32::from(b.hint()));
        let base = Data::get()?.consts.base_hint_rate / 100.0;
        for (slot, person) in self.persons.iter_mut().enumerate() {
            if person.person_type != PersonType::Card {
                person.is_hint = false;
                continue;
            }
            let card = self.base.deck.get(slot).context("灵感人头不在卡组中")?;
            let train = self
                .base
                .distribution
                .iter()
                .position(|row| row.contains(&person.person_index));
            let area = train.and_then(|i| rates.get(i)).copied().unwrap_or(global);
            // 剧本加成沿用通用发生率的加算口径。全标记按指令另判，避免跨格传播。
            let bonus = card.card_value().hint_prob_increase + review + area;
            let probability = base * (1.0 + f64::from(bonus) / 100.0);
            person.is_hint = rng.random_bool(probability.clamp(0.0, 1.0));
        }
        Ok(())
    }

    // 指定单格时取该训练的全部人头。岛训练只映射已建成格，同一人优先保留友情所在格。
    fn positions(&self, built: &[u16; 6], target: Option<usize>) -> Result<Vec<Option<usize>>> {
        let rows = &self.base.distribution;
        ensure!(rows.len() == 5, "训练分布应有五格");
        if target.is_none()
            && let Some(slot) = self.person_index_of_card(30160)
        {
            // 五训只有槽位，没有本体标记。先查全部格，避免把未建设格上的本体过滤掉。
            let raw = i32::try_from(slot)?;
            let mut trains = rows.iter().enumerate().filter(|(_, row)| row.contains(&raw));
            if let Some((first, _)) = trains.next() {
                let outside = built[first] != Facilities::INITIAL[first];
                let inside = built[5] != Facilities::INITIAL[5] && self.house.contains(&slot);
                ensure!(
                    trains.next().is_none() && !(outside && inside),
                    "卡 30160 在多个位置，岛训练无法区分本体与分身"
                );
            }
        }
        let mut positions = vec![None; self.persons.len()];
        for (train, row) in rows.iter().enumerate() {
            let active = match target {
                Some(slot) => train == slot,
                None => built[train] != Facilities::INITIAL[train],
            };
            if !active {
                continue;
            }
            ensure!(row.len() <= 5, "第 {} 格超过五人", train + 1);
            for &raw in row {
                // 通用帧可有负数占位；分身复用原人头序号。
                let Ok(index) = usize::try_from(raw) else {
                    continue;
                };
                let seat = positions.get_mut(index).context("训练人头下标越界")?;
                if seat.is_none() || self.is_shining_at(index, train) {
                    *seat = Some(train);
                }
            }
        }
        Ok(positions)
    }

    fn seat_house(&mut self, built: &[u16; 6], rng: &mut impl Rng) -> Result<()> {
        self.house.clear();
        if built[5] == Facilities::INITIAL[5] {
            return Ok(());
        }
        let outside = self.positions(built, None)?;
        for (index, person) in self.persons.iter().enumerate() {
            if outside[index].is_none()
                && (person.card_id.is_some() || person.person_type == PersonType::Npc)
                && self.person_is_available(index)
            {
                self.house.push(index);
            }
        }
        if self.house.len() > 5 {
            // 卡组前缀保证支援先于额外 PJ。只打散超编的同类候选，等概率是离线假设。
            let cards = self.house.partition_point(|&index| index < self.base.deck.len());
            if cards > 5 {
                self.house[..cards].shuffle(rng);
            } else if cards < 5 {
                self.house[cards..].shuffle(rng);
            }
            self.house.truncate(5);
        }
        Ok(())
    }

    /// 按当期设施和行动前面板读取参训者，无随机消费。
    pub(super) fn participants(&self, action: &Action) -> Result<Participants> {
        self.participants_at(action, &self.built()?)
    }

    fn participants_at(&self, action: &Action, built: &[u16; 6]) -> Result<Participants> {
        let target = match action {
            Action::Train(i) => Some(usize::from(*i)),
            Action::IslandTrain => None,
            _ => bail!("该行动没有参训人员"),
        };
        let command = action.command_id(self.day()?)?.context("缺少训练指令")?;
        let effects = self.data.effects(built, command, 0)?;
        let island = target.is_none();
        let house = island && built[5] != Facilities::INITIAL[5];
        if house {
            ensure!(self.house.len() <= 5, "海之家超过五人");
            ensure!(self.house.iter().all(|&i| i < self.persons.len()), "海之家人头下标越界");
        }
        let mut participants = Participants {
            island,
            collect_all: effects.collect_all,
            ..Participants::default()
        };
        for (index, train) in self.positions(built, target)?.into_iter().enumerate() {
            if !(train.is_some() || house && self.house.contains(&index)) {
                continue;
            }
            let person = &self.persons[index];
            if let Some(id) = person.card_id {
                let card = self.base.deck.get(index).context("支援人头下标越界")?;
                ensure!(id == card.card_id, "卡组与人头槽位不符");
                participants.supports.push(Support {
                    slot: index,
                    train,
                    shining: train.is_some_and(|t| self.is_shining_at(index, t)),
                });
                if person.person_type == PersonType::Card && (person.is_hint || effects.all_hints) {
                    participants.hints.push(index);
                }
            } else if person.person_type == PersonType::Npc {
                if train.is_some() {
                    participants.outside_pj += 1;
                } else {
                    participants.inside_pj += 1;
                }
            } else if !island && matches!(person.person_type, PersonType::Yayoi | PersonType::Reporter) {
                participants.social.push(index);
            }
        }
        Ok(participants)
    }

    /// 成功训练写入点数、属性和用券记录前，核对本次牵绊能否完整结算。
    pub(super) fn validate_training_bonds(&self, participants: &Participants) -> Result<()> {
        self.training_bond_bonus(participants).map(|_| ())
    }

    fn training_bond_bonus(&self, participants: &Participants) -> Result<i32> {
        ensure!(
            participants.hints().iter().all(|&slot| slot < self.base.deck.len()),
            "领取灵感的卡槽越界"
        );
        let mut bonus = 0;
        for (slot, card) in self.base.deck.iter().enumerate() {
            let id = card.card_id;
            if id == 30207 && self.card_unlocked(card) {
                ensure!(!participants.island, "卡 30207 的岛训练牵绊加成范围尚未核实");
                let (22, &[121, all @ 1, together @ 2, 0, 0, 0]) =
                    (card.data.unique_effect_type, card.data.unique_effect_param.as_slice())
                else {
                    bail!("卡 30207 的训练牵绊固有参数不匹配");
                };
                let present = participants.supports().any(|(index, _)| index == slot);
                bonus = all + if present { together } else { 0 };
            }
            if participants.island && card.card_type >= 5 {
                ensure!(
                    card.data.chara_id == 9049 && Some(id) == self.base.friend.card_id,
                    "卡 {id} 的友人或团体岛训练牵绊尚未核实"
                );
            }
        }
        Ok(bonus)
    }

    /// 只发放成功行动本身的牵绊。返回的卡槽由后续灵感事件另发奖励。
    pub(super) fn reward_participants(
        &mut self,
        participants: &Participants,
        rng: &mut impl Rng,
    ) -> Result<Vec<usize>> {
        let bonus = self.training_bond_bonus(participants)?;
        for index in 0..self.base.deck.len() {
            if !participants.island && !participants.supports().any(|(slot, _)| slot == index) {
                continue;
            }
            // 友人和团体同训 +4。岛训练全队另 +3，目前仅普通卡和塔克有结算依据。
            let base = if self.base.deck[index].card_type < 5 { 7 } else { 4 };
            let value = base + bonus + if participants.island { 3 } else { 0 };
            self.base.add_friendship(&mut self.persons, index, value);
        }
        for &index in &participants.social {
            self.add_staff_bond(index, 2)?;
        }
        Ok(participants.recipients(rng))
    }
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;
    use crate::game::replay::game_for_replay;
    use crate::game::{BuildPlan, Stage};

    fn lineup(first: [u32; 3]) -> Result<IslandGame> {
        let fixture = game_for_replay()?;
        let mut game = IslandGame::newgame(
            102902,
            &[first[0], first[1], first[2], 302574, 300194, 300440],
            fixture.base.inherit.clone(),
            &fixture.base.race_grades,
            fixture.data.clone(),
        )?;
        game.stage = Stage::Train;
        game.reset_distribution();
        Ok(game)
    }

    fn set_bond(game: &mut IslandGame, slot: usize, value: i32) {
        let change = value - game.persons[slot].friendship;
        game.base.add_friendship(&mut game.persons, slot, change);
        assert_eq!(game.base.deck[slot].friendship, value);
    }

    #[test]
    fn specialty_uses_the_master_base_until_both_bond_and_level_unlock() -> Result<()> {
        // 两服等级 30/35/40/45/50 的基础擅长率，分别核对卡表已合入固有的面板。
        for rank in 0..5 {
            let initial = lineup([301280 + rank, 301550 + rank, 301710 + rank])?;
            for taiwan in [false, true] {
                let mut game = initial.clone();
                if taiwan {
                    game.use_taiwan_training()?;
                }
                for slot in 0..3 {
                    let (base, active) = if slot == 2 {
                        (20, 68)
                    } else {
                        [(20, 68), (25, 75), (30, 82), (35, 89), (35, 89)][rank as usize]
                    };
                    assert_eq!(game.base.deck[slot].card_value().deyilv, active as f32);
                    set_bond(&mut game, slot, 79);
                    assert_eq!(game.deyilv(slot as i32), base as f32);
                    set_bond(&mut game, slot, 80);
                    let unlocked = !taiwan || slot == 0 || rank >= 2;
                    let expected = if unlocked { active } else { base };
                    for _ in 0..2 {
                        assert_eq!(game.deyilv(slot as i32), expected as f32);
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn facility_and_tucker_multiply_the_selected_specialty_weight_once() -> Result<()> {
        let mut game = lineup([301280, 301550, 301710])?;
        game.specialty[4] = 50;
        set_bond(&mut game, 0, 79);
        set_bond(&mut game, 1, 80);
        assert_eq!(game.deyilv(0), 80.0);
        assert_eq!(game.deyilv(1), 152.0);
        game.queue_tucker_training([0, 1, 3].into_iter())?;
        game.begin_tucker(5, &mut StdRng::seed_from_u64(5))?;
        assert_eq!(game.deyilv(0), 188.0);
        assert_eq!(game.deyilv(1), 303.2);
        Ok(())
    }

    #[test]
    fn unknown_friend_placement_stops_before_drawing_but_accepts_an_observed_board() -> Result<()> {
        for id in [30160, 30188] {
            let mut game = lineup([id * 10 + 4, 302604, 300624])?;
            let mut rng = StdRng::seed_from_u64(17);
            assert_eq!(game.persons[0].person_type, PersonType::OtherFriend);
            assert!(game.person_is_available(0));
            assert!(!game.person_is_available(3));
            set_bond(&mut game, 0, 59);
            game.distribute_all(&mut rng)?;
            game.reset_distribution();
            game.base.distribution[0] = vec![0, 1];
            set_bond(&mut game, 0, 60);
            let mut t3 = game.clone();
            t3.base.turn = 2;
            t3.house = vec![2];
            let before = t3.clone();
            let stream = rng.clone();
            for result in [t3.distribute_all(&mut rng), t3.prepare_roster(&mut rng)] {
                let error = result.unwrap_err().to_string();
                assert!(error.contains(&id.to_string()) && error.contains("60"), "{error}");
                assert_eq!(t3, before);
                assert_eq!(rng, stream);
            }
            let speed = Action::Train(0);
            game.training_preview(&speed)?;
            game.settle_training(&speed, true, &mut rng)?;
            assert_eq!(game.persons[0].friendship, 64);
            assert_eq!(game.base.deck[0].friendship, 64);
        }
        Ok(())
    }

    #[test]
    fn observed_double_position_is_local_to_each_training_and_ambiguous_on_the_island() -> Result<()> {
        let mut game = lineup([301604, 302604, 300624])?;
        set_bond(&mut game, 0, 60);
        game.base.distribution[0] = vec![0, 1];
        game.base.distribution[1] = vec![0, 2];
        for slot in 0..2 {
            let people = game.participants(&Action::Train(slot))?;
            assert_eq!(people.support_count(), 2);
            assert_eq!(people.supports().next(), Some((0, Some(usize::from(slot)))));
        }
        let mut built = [10110, 10210, 10300, 10400, 10500, 10610];
        for state in [10210, 10200] {
            built[1] = state;
            let error = game.participants_at(&Action::IslandTrain, &built).unwrap_err();
            assert!(error.to_string().contains("本体"));
        }
        game.base.distribution[1].clear();
        assert_eq!(game.participants_at(&Action::IslandTrain, &built)?.support_count(), 2);
        game.house = vec![0];
        assert!(game.participants_at(&Action::IslandTrain, &built).is_err());
        Ok(())
    }

    #[test]
    fn training_bonds_depend_on_the_actual_30207_slot_and_only_reward_supports_once() -> Result<()> {
        let mut initial = lineup([302074, 301604, 300674])?;
        initial.add_project_members(1);
        let pj = initial.person_index_of_type(PersonType::Npc).context("额外 PJ")?;
        let mut rng = StdRng::seed_from_u64(27);
        // 每次只让一张友人或团体与普通卡、PJ 同训，塔克在槽 3。
        for slot in 0..4 {
            let mut game = initial.clone();
            game.base.distribution[0] = vec![slot as i32, 4, pj as i32];
            game.persons[slot].is_hint = true;
            game.persons[4].is_hint = true;
            let people = game.participants(&Action::Train(0))?;
            assert_eq!(people.hints(), [4]);
            assert_eq!(game.reward_participants(&people, &mut rng)?, [4]);
            let bonus = if slot == 0 { 3 } else { 1 };
            for index in 0..6 {
                let delta = if index == slot {
                    4 + bonus
                } else if index == 4 {
                    7 + bonus
                } else {
                    0
                };
                let expected = initial.persons[index].friendship + delta;
                assert_eq!(game.persons[index].friendship, expected);
                assert_eq!(game.base.deck[index].friendship, expected);
            }
            assert_eq!(game.persons[pj].friendship, 0);
        }
        let mut game = initial;
        let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
        game.base.distribution[0] = vec![4, chair as i32];
        set_bond(&mut game, 4, 94);
        game.base.uma.flags.aijiao = true;
        let people = game.participants(&Action::Train(0))?;
        game.reward_participants(&people, &mut rng)?;
        assert_eq!(game.persons[chair].friendship, 4);
        assert_eq!(game.persons[4].friendship, 100);
        assert_eq!(game.base.deck[4].friendship, 100);
        Ok(())
    }

    #[test]
    fn unverified_island_bonds_preserve_preview_ticket_rewards_and_random_stream() -> Result<()> {
        let mut rng = StdRng::seed_from_u64(7);
        for id in [30160, 30188, 30207, 30067] {
            let mut game = lineup([id * 10 + 4, 302604, 300624])?;
            let data = game.data.clone();
            for day in 1..=6 {
                let progress = game.progress_mut()?;
                if day == 3 {
                    progress.commit(&data, day, &BuildPlan::ordered(&[10610, 10110, 10210])?)?;
                }
                progress.record(day, if day < 3 { 0 } else { 60 }, false)?;
                progress.end(day)?;
            }
            game.base.turn = 6;
            for house in [vec![0, 1], vec![1]] {
                game.house = house;
                let action = Action::IslandTrain;
                let before = game.clone();
                let stream = rng.clone();
                assert!(game.training_preview(&action)?.development > 0);
                let error = game.settle_training(&action, true, &mut rng).unwrap_err().to_string();
                assert!(error.contains(&id.to_string()) && error.contains("牵绊"), "{error}");
                assert_eq!(game, before);
                assert_eq!(rng, stream);
            }
        }
        Ok(())
    }

    #[test]
    fn project_opening_and_reviews_append_pj_after_the_deck_and_staff() -> Result<()> {
        let mut game = game_for_replay()?;
        let mut rng = StdRng::seed_from_u64(13);
        let tucker = game.person_index_of_card(30257).context("塔克")?;
        let reporter = game.person_index_of_type(PersonType::Reporter).context("记者")?;
        let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
        let pj = |g: &IslandGame| g.persons.iter().filter(|p| p.person_type == PersonType::Npc).count();
        for turn in 0..3 {
            game.base.turn = turn;
            game.prepare_roster(&mut rng)?;
            assert_eq!(game.person_is_available(tucker), turn == 2);
            assert!(game.person_is_available(0));
            assert_eq!(pj(&game), if turn == 2 { 6 } else { 0 });
            assert_eq!(game.base.distribution.len(), 5);
            assert!(game.base.distribution.iter().all(|row| row.len() <= 5));
            if turn < 2 {
                assert!(!game.base.distribution.iter().flatten().any(|&p| p == tucker as i32));
            }
        }
        game.base.turn = 12;
        assert!(!game.person_is_available(reporter));
        game.base.turn = 13;
        assert!(game.person_is_available(reporter));
        for (period, expected) in [(1, 6), (2, 9), (3, 9), (4, 12), (5, 12)] {
            game.review_roster(period, 2)?;
            assert_eq!(pj(&game), expected);
            assert_eq!(game.persons[chair].friendship, 5 * i32::from(period));
        }
        Ok(())
    }

    #[test]
    fn absent_pj_can_enter_the_house_without_displacing_anyone_from_training() -> Result<()> {
        let mut baseline = game_for_replay()?;
        baseline.base.turn = 20;
        baseline.base.absent_rate_drop = 20;
        let friend = baseline.persons.len();
        baseline.add_person(BasePerson {
            person_type: PersonType::OtherFriend,
            train_type: 5,
            ..BasePerson::default()
        });
        let pj = baseline.persons.len();
        let mut game = baseline.clone();
        game.add_project_members(1);
        let mut replay = game.clone();
        let states = [10110, 10210, 10310, 10410, 10510, 10630];
        let mut saw_friend = false;
        let mut saw_pj_outside = false;
        let mut saw_pj_inside = false;
        for seed in 0..64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut repeated = rng.clone();
            let mut reference = rng.clone();
            baseline.distribute_roster(&mut reference)?;
            let absent = reference.random_bool(1.0 / 11.0);
            game.distribute_roster(&mut rng)?;
            if absent {
                assert_eq!(game.base.distribution, baseline.base.distribution);
                assert_eq!(rng, reference, "缺席 PJ 不应消耗落位抽签");
            }
            game.seat_house(&states, &mut rng)?;
            replay.distribute_roster(&mut repeated)?;
            replay.seat_house(&states, &mut repeated)?;
            assert_eq!(game.base.distribution, replay.base.distribution);
            assert_eq!(game.house, replay.house);
            assert_eq!(rng, repeated);
            let mut seen = vec![false; game.persons.len()];
            for &index in game.base.distribution.iter().flatten() {
                let slot = usize::try_from(index)?;
                assert!(!seen[slot], "五格内重复人头 {slot}");
                seen[slot] = true;
            }
            assert_eq!(seen[pj], !absent);
            saw_friend |= seen[friend];
            saw_pj_outside |= seen[pj];
            for &slot in &game.house {
                assert!(!seen[slot], "海之家重复人头 {slot}");
                seen[slot] = true;
            }
            saw_pj_inside |= absent && game.house.contains(&pj);
        }
        assert!(saw_friend && saw_pj_outside && saw_pj_inside);
        Ok(())
    }

    #[test]
    fn island_merges_clones_and_seats_absent_supports_before_extra_pj() -> Result<()> {
        let mut game = game_for_replay()?;
        let mut rng = StdRng::seed_from_u64(7);
        game.base.turn = 42;
        game.add_project_members(6);
        game.reset_distribution();
        let pj = game.person_index_of_type(PersonType::Npc).context("PJ")? as i32;
        let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")? as i32;
        // T43 的三张友情卡分布在两格。额外放入跨格重复人员、未建格与缺席标记。
        game.base.distribution[0] = vec![0, 4, 1, pj, chair];
        game.base.distribution[1] = vec![1, pj, pj + 1];
        game.base.distribution[2] = vec![2];
        for slot in [0, 1, 4] {
            game.base.add_friendship(&mut game.persons, slot, 80);
        }
        game.persons[3].is_hint = true;
        let mut states = [10110, 10210, 10300, 10400, 10500, 10610];
        game.seat_house(&states, &mut rng)?;
        let members = game.participants_at(&Action::IslandTrain, &states)?;
        assert_eq!((members.outside_supports(), members.inside_supports()), (3, 3));
        assert_eq!((members.outside_pj(), members.inside_pj(), members.count()), (2, 2, 10));
        assert_eq!((members.shining_count(), members.shining_facilities()), (3, 2));
        assert!(members.is_shining(1));
        assert_eq!(members.hints(), [3]);
        assert_eq!(members.recipients(&mut rng), [3]);
        assert_eq!(game.participants_at(&Action::Train(0), &states)?.count(), 4);
        states[0] = 10100;
        states[1] = 10200;
        game.seat_house(&states, &mut rng)?;
        let members = game.participants_at(&Action::IslandTrain, &states)?;
        assert_eq!((members.count(), members.inside_supports()), (5, 5));
        game.seat_house(&Facilities::INITIAL, &mut rng)?;
        assert!(game.house.is_empty());
        Ok(())
    }

    #[test]
    fn skilled_speed_only_marks_and_collects_everyone_for_3601() -> Result<()> {
        let mut game = game_for_replay()?;
        let mut rng = StdRng::seed_from_u64(56);
        let states = [10152, 10241, 10342, 10431, 10510, 10630];
        for (day, speed, marked) in [(56, [1, 2, 4], &[1, 2, 4][..]), (71, [0, 1, 3], &[0, 3][..])] {
            game.base.turn = day - 1;
            game.reset_distribution();
            game.base.distribution[0] = speed.to_vec();
            for &slot in marked {
                game.persons[slot].is_hint = true;
            }
            for action in [Action::Train(0), Action::IslandTrain] {
                let members = game.participants_at(&action, &states)?;
                assert_eq!(members.hints(), marked);
                let claimed = members.recipients(&mut rng);
                assert_eq!(claimed.len(), 1);
                assert!(marked.contains(&claimed[0]));
            }
        }
        game.reset_distribution();
        game.base.distribution[0] = vec![0, 1, 5];
        game.base.distribution[2] = vec![2, 3];
        for day in [61, 77] {
            game.base.turn = day - 1;
            let speed = game.participants_at(&Action::Train(0), &states)?;
            assert_eq!(speed.hints(), [0, 1]);
            assert_eq!(speed.recipients(&mut rng), [0, 1]);
            let power = game.participants_at(&Action::Train(2), &states)?;
            assert_eq!(power.hints(), [2, 3]);
            assert_eq!(power.recipients(&mut rng).len(), 1);
        }
        Ok(())
    }

    #[test]
    fn taiwan_charm_applies_to_supports_but_not_staff_training_or_reviews() -> Result<()> {
        let mut game = game_for_replay()?;
        game.use_taiwan_training()?;
        game.base.uma.flags.aijiao = true;
        let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
        let reporter = game.person_index_of_type(PersonType::Reporter).context("记者")?;
        game.persons[chair].friendship = 4;
        game.review_roster(1, 2)?;
        assert_eq!(game.persons[chair].friendship, 9);
        game.reset_distribution();
        game.base.distribution[0] = vec![0, chair as i32, reporter as i32];
        let before = game.persons[0].friendship;
        let team = game.participants(&Action::Train(0))?;
        game.reward_participants(&team, &mut StdRng::seed_from_u64(15))?;
        assert_eq!(
            (game.persons[chair].friendship, game.persons[reporter].friendship),
            (11, 2)
        );
        assert_eq!(game.persons[0].friendship, before + 9);
        assert_eq!(game.base.deck[0].friendship, before + 9);
        game.persons[chair].friendship = 98;
        game.review_roster(3, 2)?;
        assert_eq!(game.persons[chair].friendship, 100);
        Ok(())
    }

    #[test]
    fn island_bonds_reach_absent_cards_before_hint_rewards() -> Result<()> {
        let fixture = game_for_replay()?;
        let mut game = IslandGame::newgame(
            102902,
            &[302574, 302604, 300624, 302634, 300194, 300440],
            fixture.base.inherit.clone(),
            &fixture.base.race_grades,
            fixture.data.clone(),
        )?;
        let mut rng = StdRng::seed_from_u64(15);
        game.base.turn = 14;
        game.reset_distribution();
        let chair = game.person_index_of_type(PersonType::Yayoi).context("理事长")?;
        game.base.distribution[0] = vec![0, 1];
        game.base.distribution[1] = vec![2, chair as i32];
        let before: Vec<_> = game.persons.iter().map(|p| p.friendship).collect();
        for train in [0, 1] {
            let members = game.participants(&Action::Train(train))?;
            assert!(game.reward_participants(&members, &mut rng)?.is_empty());
        }
        for (index, change) in [(0, 4), (1, 7), (2, 7), (chair, 2)] {
            assert_eq!(game.persons[index].friendship, before[index] + change);
        }
        game.base.uma.flags.aijiao = true;
        game.base.distribution[0] = vec![3, 4];
        game.persons[3].is_hint = true;
        game.persons[4].is_hint = true;
        let states = [10110, 10200, 10300, 10400, 10500, 10600];
        let members = game.participants_at(&Action::IslandTrain, &states)?;
        let actual = game.reward_participants(&members, &mut rng)?;
        assert_eq!(actual.len(), 1);
        assert!(members.hints().contains(&actual[0]));
        for (slot, delta) in [13, 19, 19, 12, 12, 12].into_iter().enumerate() {
            assert_eq!(game.persons[slot].friendship, before[slot] + delta);
            assert_eq!(game.base.deck[slot].friendship, game.persons[slot].friendship);
        }
        Ok(())
    }
}

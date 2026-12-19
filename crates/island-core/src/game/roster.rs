//! 五项训练共用引擎人头。海之家只保存本回合分配到屋内的人头下标。

use anyhow::{Context, Result, bail, ensure};
use rand::Rng;
use rand::seq::IndexedRandom;
use umaai_core::Data;
use umasim::game::base::BasePerson;
use umasim::game::{Game, PersonType, bucket_of};

use super::bounded::Bounded;
use super::{Action, IslandGame, schedule};
use crate::data::{Facilities, TrainingEffects};

// 六张卡、两名工作人员，加上实录面板六格各五名额外 PJ。更长的名单按实际人数分配。
const INLINE_PERSONS: usize = 6 + 2 + 6 * 5;
const SLOT_OVERFLOW: &str = "参训者槽位数量超限";

enum Positions {
    Inline {
        seats: [Option<u8>; INLINE_PERSONS],
        len: usize,
    },
    Extended(Vec<Option<u8>>),
}

impl Positions {
    fn iter(&self) -> impl Iterator<Item = Option<u8>> + '_ {
        let seats = match self {
            Self::Inline { seats, len } => &seats[..*len],
            Self::Extended(seats) => seats.as_slice(),
        };
        seats.iter().copied()
    }
}

/// 同次训练的参训者和按其友情设施种数确定的设施效果。
pub(super) struct TrainingSetup {
    pub(super) participants: Participants,
    pub(super) facility: TrainingEffects,
}

/// 一次行动的参训者和灵感标记，均按行动前的状态确定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Participants {
    island: bool,
    // 参训位决定槽位是否有效。参训卡的位置为 None 时在海之家。
    support_mask: u8,
    shining_mask: u8,
    locations: [Option<u8>; 6],
    outside_pj: u8,
    inside_pj: u8,
    // 工作人员只参与单格训练，人头序号不受卡槽数限制。灵感只来自普通卡。
    social: Bounded<usize, 5>,
    hints: Bounded<u8, 6>,
    collect_all: bool,
}

impl Participants {
    fn new(island: bool, collect_all: bool) -> Self {
        Self {
            island,
            collect_all,
            ..Self::default()
        }
    }

    fn add_support(&mut self, slot: usize, train: Option<u8>, shining: bool, marked: bool) -> Result<()> {
        *self.locations.get_mut(slot).context("无人岛支援卡槽超过六个")? = train;
        self.support_mask |= 1 << slot;
        if shining {
            self.shining_mask |= 1 << slot;
        }
        if marked {
            self.hints.try_push(u8::try_from(slot)?).context(SLOT_OVERFLOW)?;
        }
        Ok(())
    }

    fn add_non_support(&mut self, index: usize, kind: PersonType, train: Option<u8>) -> Result<()> {
        match kind {
            PersonType::Npc if train.is_some() => self.outside_pj += 1,
            PersonType::Npc => self.inside_pj += 1,
            PersonType::Yayoi | PersonType::Reporter if !self.island => {
                self.social.try_push(index).context(SLOT_OVERFLOW)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn slots(mut mask: u8) -> impl Iterator<Item = usize> {
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let slot = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            Some(slot)
        })
    }

    /// 本次实际参训的卡槽位集，最低位为第一个卡槽。
    pub(super) fn support_mask(&self) -> u8 {
        self.support_mask
    }

    /// 指定卡槽是否实际参训，超出卡组范围时返回否。
    pub(super) fn has_support(&self, slot: usize) -> bool {
        slot < self.locations.len() && self.support_mask & (1 << slot) != 0
    }

    /// 按卡组顺序返回参训槽位及所在训练格。屋内支援没有对应的训练格。
    pub(super) fn supports(&self) -> impl Iterator<Item = (usize, Option<usize>)> + '_ {
        Self::slots(self.support_mask).map(|slot| (slot, self.locations[slot].map(usize::from)))
    }

    /// 本次实际参训的支援总数，包含参训的塔克。
    pub(super) fn support_count(&self) -> u8 {
        self.support_mask.count_ones() as u8
    }

    /// 依次返回五项训练格和海之家中的参训支援数。
    pub(super) fn support_counts(&self) -> (u8, u8) {
        let inside = self.supports().filter(|(_, train)| train.is_none()).count() as u8;
        (self.support_count() - inside, inside)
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
        slot < self.locations.len() && self.shining_mask & (1 << slot) != 0
    }

    /// 本次触发友情训练的支援数，同格多张分别计入。
    pub(super) fn shining_count(&self) -> u8 {
        self.shining_mask.count_ones() as u8
    }

    /// 海之家按有友情的不同设施计数。
    fn shining_facilities(&self) -> u8 {
        let mut active = 0u8;
        for slot in Self::slots(self.shining_mask) {
            if let Some(train) = self.locations[slot] {
                active |= 1 << train;
            }
        }
        active.count_ones() as u8
    }

    fn support_bond_targets(&self, deck_len: usize) -> impl Iterator<Item = usize> + '_ {
        (0..deck_len).filter(|&slot| self.island || self.has_support(slot))
    }

    // 岛训练全队统一追加牵绊，不叠加普通训练的同训固有。
    fn island_bond_bonus(&self) -> Option<i32> {
        self.island.then_some(3)
    }

    fn staff_bond_targets(&self) -> &[usize] {
        self.social.as_slice()
    }

    /// 按卡组顺序借用本次指令中有灵感标记的普通卡槽位。
    pub(super) fn hint_slots(&self) -> impl ExactSizeIterator<Item = usize> + '_ {
        self.hints.as_slice().iter().copied().map(usize::from)
    }

    /// 按卡组顺序导出本次指令中有灵感标记的普通卡槽位。
    pub(super) fn hint_candidates(&self) -> Vec<usize> {
        self.hint_slots().collect()
    }

    /// 是否发动本次指令中所有已标记的灵感。
    pub(super) fn all_hints(&self) -> bool {
        self.collect_all
    }

    fn recipients(&self, rng: &mut impl Rng) -> Vec<usize> {
        let hints = self.hints.as_slice();
        if self.all_hints() || hints.len() <= 1 {
            return self.hint_candidates();
        }
        // 离线沿用引擎从标记者中等概率选一人。实录只确认了领取人数。
        hints.choose(rng).copied().map(usize::from).into_iter().collect()
    }
}

impl IslandGame {
    /// 按卡组重建支援和工作人员，保留卡槽顺序。额外 PJ 由当期状态另行加入。
    pub(super) fn initialize_roster(&mut self) -> Result<()> {
        let persons: Vec<BasePerson> = self
            .base
            .deck
            .iter()
            .map(|card| {
                let mut person = BasePerson::try_from(card)?;
                if card.card_type == 5 && card.data.chara_id != 9049 {
                    person.person_type = PersonType::OtherFriend;
                }
                Ok(person)
            })
            .collect::<Result<Vec<_>>>()?;
        self.persons.clear();
        for person in persons {
            self.add_person(person);
        }
        self.add_person(BasePerson::yayoi());
        self.add_person(BasePerson::reporter());
        Ok(())
    }

    pub(super) fn add_project_members(&mut self, count: usize) {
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
        if matches!(card.card_id, 30128 | 30155 | 30171)
            && (card.friendship < 80 || !self.card_unlocked(index as usize))
        {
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
    pub(super) fn prepare_roster(&mut self, rng: &mut impl Rng) -> Result<()> {
        let day = self.day()?;
        let built = self.built()?;
        let command = if schedule::camp(day) { 3601 } else { 101 };
        let effects = self.data.effects(&built, command, 0)?;
        self.specialty = effects.specialty;
        self.base.absent_rate_drop = effects.appearance;
        if day == 3 && self.person_index_of_type(PersonType::Npc).is_none() {
            // 台服未编入塔克时，场景 NPC 113 不在编组外 PJ 名册中。
            let no_tucker = self.taiwan_training && self.base.friend.card_id.is_none();
            self.add_project_members(if no_tucker { 5 } else { 6 });
        }
        self.distribute_roster(rng)?;
        self.mark_hints(rng)?;
        self.seat_house(&built, rng)
    }

    /// 重置五格和灵感标记，按引擎顺序分配人员。额外 PJ 在落位前单独判定缺席。
    pub(super) fn distribute_roster(&mut self, rng: &mut impl Rng) -> Result<()> {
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
                if self.persons[index].person_type != kind || !self.available_today(index) {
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

    // 校验当前指令涉及的训练格，按原始顺序交给调用方去重。
    fn visit_positions(
        &self,
        built: &[u16; 6],
        target: Option<usize>,
        mut visit: impl FnMut(usize, usize),
    ) -> Result<()> {
        let rows = &self.base.distribution;
        ensure!(rows.len() == 5, "训练分布应有五格");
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
                ensure!(index < self.persons.len(), "训练人头下标越界");
                visit(index, train);
            }
        }
        Ok(())
    }

    // 岛训练只映射已建成格，同一人优先保留友情所在格。超长名单的单格训练也按实际人数映射。
    fn positions(&self, built: &[u16; 6], target: Option<usize>) -> Result<Positions> {
        let len = self.persons.len();
        let mut positions = if len <= INLINE_PERSONS {
            Positions::Inline {
                seats: [None; INLINE_PERSONS],
                len,
            }
        } else {
            Positions::Extended(vec![None; len])
        };
        let seats = match &mut positions {
            Positions::Inline { seats, .. } => &mut seats[..len],
            Positions::Extended(seats) => seats.as_mut_slice(),
        };
        self.visit_positions(built, target, |index, train| {
            let seat = &mut seats[index];
            if seat.is_none() || self.is_shining_at(index, train) {
                *seat = Some(train as u8);
            }
        })?;
        Ok(positions)
    }

    fn seat_house(&mut self, built: &[u16; 6], rng: &mut impl Rng) -> Result<()> {
        // 每个座位预留一个随机字，未建成、未超编或支援优先占座时也保持后续规则流对齐。
        let words: [u64; 5] = std::array::from_fn(|_| rng.next_u64());
        self.house.clear();
        if built[5] == Facilities::INITIAL[5] {
            return Ok(());
        }
        let outside = self.positions(built, None)?;
        for (index, (person, train)) in self.persons.iter().zip(outside.iter()).enumerate() {
            if train.is_none()
                && (person.card_id.is_some() || person.person_type == PersonType::Npc)
                && self.available_today(index)
            {
                self.house.push(index);
            }
        }
        if self.house.len() > 5 {
            // 卡组前缀保证支援先于额外 PJ。只打散超编的同类候选，等概率是离线假设。
            let cards = self.house.partition_point(|&index| index < self.base.deck.len());
            let (start, end) = if cards > 5 {
                (0, cards)
            } else {
                (cards, self.house.len())
            };
            let weights = vec![1; end - start];
            for (seat, word) in words.into_iter().enumerate().skip(start) {
                let offset = bucket_of(word, &weights[..end - seat]).context("海之家没有可选成员")?;
                self.house.swap(seat, seat + offset);
            }
            self.house.truncate(5);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn participants(&self, action: &Action) -> Result<Participants> {
        self.participants_at(action, &self.built()?)
    }

    #[cfg(test)]
    fn participants_at(&self, action: &Action, built: &[u16; 6]) -> Result<Participants> {
        let command = action.command_id(self.day()?)?.context("缺少训练指令")?;
        Ok(self.training_setup(action, command, built)?.participants)
    }

    /// 从行动前面板读取参训者和该行动指令的设施效果，不消耗随机数。
    pub(super) fn training_setup(&self, action: &Action, command: u16, built: &[u16; 6]) -> Result<TrainingSetup> {
        let target = match action {
            Action::Train(i) => Some(usize::from(*i)),
            Action::IslandTrain => None,
            _ => bail!("该行动没有参训人员"),
        };
        let mut facility = self.data.effects(built, command, 0)?;
        let island = target.is_none();
        let house = island && built[5] != Facilities::INITIAL[5];
        if house {
            ensure!(self.house.len() <= 5, "海之家超过五人");
            ensure!(self.house.iter().all(|&i| i < self.persons.len()), "海之家人头下标越界");
        }
        let mut participants = Participants::new(island, facility.collect_all);
        let mut add = |index: usize, train: Option<u8>| -> Result<()> {
            let person = &self.persons[index];
            if let Some(id) = person.card_id {
                let card = self.base.deck.get(index).context("支援人头下标越界")?;
                ensure!(id == card.card_id, "卡组与人头槽位不符");
                let shining = train.is_some_and(|t| self.is_shining_at(index, usize::from(t)));
                let marked = person.person_type == PersonType::Card && (person.is_hint || facility.all_hints);
                participants.add_support(index, train, shining, marked)
            } else {
                participants.add_non_support(index, person.person_type, train)
            }
        };
        if let Some(train) = target
            && self.persons.len() <= u64::BITS as usize
        {
            // 先校验整格再核对卡号。分身合并后按人头升序处理，保留卡组和灵感顺序。
            let mut mask = 0u64;
            self.visit_positions(built, target, |index, _| mask |= 1 << index)?;
            while mask != 0 {
                let index = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                add(index, Some(train as u8))?;
            }
        } else {
            for (index, train) in self.positions(built, target)?.iter().enumerate() {
                if train.is_some() || house && self.house.contains(&index) {
                    add(index, train)?;
                }
            }
        }
        // 只有岛训练的上层加成取决于参训者去重后的友情设施种数。
        if island {
            let slots = participants.shining_facilities();
            if slots != 0 {
                facility = self.data.effects(built, command, usize::from(slots))?;
            }
        }
        Ok(TrainingSetup { participants, facility })
    }

    /// 成功训练写入点数、属性和用券记录前，核对本次牵绊能否完整结算。
    pub(super) fn validate_training_bonds(&self, participants: &Participants) -> Result<()> {
        self.training_bond_bonus(participants).map(|_| ())
    }

    fn training_bond_bonus(&self, participants: &Participants) -> Result<i32> {
        ensure!(
            participants.hint_slots().all(|slot| slot < self.base.deck.len()),
            "领取灵感的卡槽越界"
        );
        if let Some(bonus) = participants.island_bond_bonus() {
            return Ok(bonus);
        }
        let mut bonus = 0;
        for (slot, card) in self.base.deck.iter().enumerate() {
            if card.card_id == 30207 && self.card_unlocked(slot) {
                let (22, &[121, all @ 1, together @ 2, 0, 0, 0]) =
                    (card.data.unique_effect_type, card.data.unique_effect_param.as_slice())
                else {
                    bail!("卡 30207 的训练牵绊固有参数不匹配");
                };
                let present = participants.has_support(slot);
                bonus = all + if present { together } else { 0 };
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
        for index in participants.support_bond_targets(self.base.deck.len()) {
            // 友人和团体同训 +4，未适配的友人或团体沿用此规则。
            let base = if self.base.deck[index].card_type < 5 { 7 } else { 4 };
            self.base.add_friendship(&mut self.persons, index, base + bonus);
        }
        for &index in participants.staff_bond_targets() {
            self.add_staff_bond(index, 2)?;
        }
        Ok(participants.recipients(rng))
    }
}

#[cfg(test)]
mod tests {
    use rand::rngs::StdRng;
    use rand::{RngCore, SeedableRng};

    use super::*;
    use crate::game::test_game;
    use crate::game::{BuildPlan, Stage};

    fn lineup(first: [u32; 3]) -> Result<IslandGame> {
        let fixture = test_game()?;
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
    fn friends_use_standard_placement_after_sixty_bond() -> Result<()> {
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
            let mut reference = t3.clone();
            set_bond(&mut reference, 0, 59);
            let mut stream = rng.clone();
            t3.distribute_all(&mut rng)?;
            reference.distribute_all(&mut stream)?;
            assert_eq!(t3.base.distribution, reference.base.distribution);
            assert_eq!(rng, stream);
            t3.prepare_roster(&mut rng)?;
            reference.prepare_roster(&mut stream)?;
            assert_eq!(t3.base.distribution, reference.base.distribution);
            assert_eq!(rng, stream);
            let speed = Action::Train(0);
            game.training_preview(&speed)?;
            game.settle_training(&speed, true, &mut rng)?;
            assert_eq!(game.persons[0].friendship, 64);
            assert_eq!(game.base.deck[0].friendship, 64);
        }
        Ok(())
    }

    #[test]
    fn positions_use_actual_roster_bounds_and_only_validate_active_rows() -> Result<()> {
        let mut game = test_game()?;
        let built = [10110, 10210, 10300, 10400, 10500, 10610];
        set_bond(&mut game, 1, 80);
        for count in [20, INLINE_PERSONS, INLINE_PERSONS + 1, 63, 64, 65, 300] {
            game.add_project_members(count - game.persons.len());
            game.reset_distribution();
            let last = i32::try_from(count - 1)?;
            game.base.distribution[0] = vec![-1, last, 1, last, 0];
            game.base.distribution[1] = vec![1, last];
            game.base.distribution[2] = vec![last + 1];
            game.house = vec![1, count - 1, count - 2];

            let speed = game.participants_at(&Action::Train(0), &built)?;
            assert_eq!(speed.supports().collect::<Vec<_>>(), [(0, Some(0)), (1, Some(0))]);
            assert_eq!((speed.outside_pj(), speed.inside_pj()), (1, 0));
            let island = game.participants_at(&Action::IslandTrain, &built)?;
            assert_eq!(island.supports().collect::<Vec<_>>(), [(0, Some(0)), (1, Some(1))]);
            assert_eq!((island.outside_pj(), island.inside_pj()), (1, 1));
            let err = game.participants_at(&Action::Train(2), &built).unwrap_err();
            assert_eq!(err.to_string(), "训练人头下标越界");
        }
        Ok(())
    }

    #[test]
    fn single_training_checks_every_index_before_card_ids() -> Result<()> {
        let mut game = test_game()?;
        game.reset_distribution();
        game.persons[0].card_id = Some(0);
        for count in [63, 64, 65, 300] {
            game.add_project_members(count - game.persons.len());
            game.base.distribution[0] = vec![0, -1, 0, i32::try_from(count)?];
            let error = game.participants(&Action::Train(0)).unwrap_err();
            assert_eq!(error.to_string(), "训练人头下标越界");
            game.base.distribution[0].truncate(3);
            let error = game.participants(&Action::Train(0)).unwrap_err();
            assert_eq!(error.to_string(), "卡组与人头槽位不符");
        }
        Ok(())
    }

    #[test]
    fn staff_bonds_keep_full_person_indices_in_a_full_row() -> Result<()> {
        let mut game = test_game()?;
        game.add_project_members(256 - game.persons.len());
        for _ in 0..5 {
            game.add_person(BasePerson::reporter());
        }
        game.reset_distribution();
        game.base.distribution[0] = vec![260, 259, 258, 257, 256];
        let members = game.participants(&Action::Train(0))?;
        assert_eq!(members.staff_bond_targets(), [256, 257, 258, 259, 260]);
        let mut rng = StdRng::seed_from_u64(19);
        let before = rng.clone();
        assert!(game.reward_participants(&members, &mut rng)?.is_empty());
        assert_eq!(rng, before);
        assert!(game.persons[256..].iter().all(|staff| staff.friendship == 2));
        game.base.distribution[0].push(6);
        let error = game.participants(&Action::Train(0)).err().context("未拒绝超员")?;
        assert_eq!(error.to_string(), "第 1 格超过五人");
        Ok(())
    }

    #[test]
    fn six_marked_cards_keep_deck_order_and_hint_rng_after_merging_clones() -> Result<()> {
        let fixture = test_game()?;
        let mut game = IslandGame::newgame(
            100101,
            &[302424, 302464, 302484, 302564, 302604, 302644],
            fixture.base.inherit.clone(),
            &fixture.base.race_grades,
            fixture.data.clone(),
        )?;
        game.reset_distribution();
        game.base.distribution[0] = vec![4, 2, 0, 2];
        game.base.distribution[1] = vec![3, 0];
        game.house = vec![5, 1, 4];
        for slot in 0..6 {
            set_bond(&mut game, slot, 0);
            game.persons[slot].is_hint = true;
        }
        let built = [10110, 10210, 10300, 10400, 10500, 10610];
        let speed = game.participants_at(&Action::Train(0), &built)?;
        assert_eq!(speed.support_mask(), 0b01_0101);
        assert_eq!(speed.hint_candidates(), [0, 2, 4]);
        for slot in [6, usize::MAX] {
            assert!(!speed.has_support(slot));
            assert!(!speed.is_shining(slot));
        }
        let members = game.participants_at(&Action::IslandTrain, &built)?;
        assert_eq!(members.support_mask(), 0b11_1111);
        assert_eq!(
            members.supports().collect::<Vec<_>>(),
            [
                (0, Some(0)),
                (1, None),
                (2, Some(0)),
                (3, Some(1)),
                (4, Some(0)),
                (5, None)
            ]
        );
        let slots = [0usize, 1, 2, 3, 4, 5];
        assert_eq!(members.hint_candidates(), slots);
        let mut rng = StdRng::seed_from_u64(42);
        let mut reference = rng.clone();
        for _ in 0..32 {
            let expected = *slots.choose(&mut reference).context("六卡灵感")?;
            assert_eq!(members.recipients(&mut rng), [expected]);
            assert_eq!(rng, reference);
        }
        Ok(())
    }

    #[test]
    fn rejects_a_seventh_support_even_with_a_matching_person() -> Result<()> {
        let mut game = test_game()?;
        game.base.deck.push(game.base.deck[0].clone());
        game.initialize_roster()?;
        game.reset_distribution();
        game.base.distribution[0] = vec![6];
        let error = game.participants(&Action::Train(0)).err().context("未拒绝超编")?;
        assert_eq!(error.to_string(), "无人岛支援卡槽超过六个");

        game.persons[6].card_id = Some(0);
        let error = game.participants(&Action::Train(0)).err().context("未拒绝卡号不符")?;
        assert_eq!(error.to_string(), "卡组与人头槽位不符");
        Ok(())
    }

    #[test]
    fn double_position_counts_once_on_the_island() -> Result<()> {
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
            let members = game.participants_at(&Action::IslandTrain, &built)?;
            assert_eq!(members.support_count(), if state == 10210 { 3 } else { 2 });
            assert_eq!(members.supports().next(), Some((0, Some(0))));
        }
        game.base.distribution[1].clear();
        game.house = vec![0];
        let members = game.participants_at(&Action::IslandTrain, &built)?;
        assert_eq!(members.support_counts(), (2, 0));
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
            assert_eq!(people.hint_candidates(), [4]);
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
    fn island_bonds_use_the_base_rule_for_friends_and_groups() -> Result<()> {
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
                let mut branch = game.clone();
                branch.house = house;
                let action = Action::IslandTrain;
                let stream = rng.clone();
                let preview = branch.training_preview(&action)?;
                assert!(preview.development > 0);
                branch.settle_training(&action, true, &mut rng)?;
                assert_eq!(branch.persons[0].friendship, game.persons[0].friendship + 7);
                assert_eq!(branch.persons[1].friendship, game.persons[1].friendship + 10);
                assert_eq!(branch.progress()?.view().tickets, 0);
                assert_eq!(branch.progress()?.view().points, 240 + u32::from(preview.development));
                assert_eq!(rng, stream);
            }
        }
        Ok(())
    }

    #[test]
    fn project_opening_and_reviews_append_pj_after_the_deck_and_staff() -> Result<()> {
        let mut game = test_game()?;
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
        let mut baseline = test_game()?;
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
    fn house_reserves_five_words_regardless_of_overflow_or_construction() -> Result<()> {
        let mut game = test_game()?;
        game.base.turn = 20;
        game.add_project_members(12);
        let mut expected = StdRng::seed_from_u64(42);
        for _ in 0..5 {
            expected.next_u64();
        }
        for (house, outside) in [(10600, 0), (10610, 0), (10610, 1), (10610, 4)] {
            let mut rng = StdRng::seed_from_u64(42);
            game.reset_distribution();
            game.base.distribution[0] = (0..outside).collect();
            game.seat_house(&[10110, 10200, 10300, 10400, 10500, house], &mut rng)?;
            assert_eq!(rng, expected);
            if house == 10600 {
                assert!(game.house.is_empty());
                continue;
            }
            assert_eq!(game.house.len(), 5);
            let cards = game.house.iter().filter(|&&i| i < game.base.deck.len()).count();
            assert_eq!(cards, (6 - outside as usize).min(5));
            for (i, slot) in game.house.iter().enumerate() {
                assert!(!game.house[..i].contains(slot));
            }
        }
        Ok(())
    }

    #[test]
    fn island_merges_clones_and_seats_absent_supports_before_extra_pj() -> Result<()> {
        let mut game = test_game()?;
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
        let setup = game.training_setup(&Action::IslandTrain, 3101, &states)?;
        assert_eq!(setup.facility, game.data.effects(&states, 3101, 2)?);
        let members = setup.participants;
        assert_eq!(members.support_counts(), (3, 3));
        assert_eq!((members.outside_pj(), members.inside_pj(), members.count()), (2, 2, 10));
        assert_eq!((members.shining_count(), members.shining_facilities()), (3, 2));
        assert!(members.is_shining(1));
        assert_eq!(members.hint_candidates(), [3]);
        let before = rng.clone();
        assert_eq!(members.recipients(&mut rng), [3]);
        assert_eq!(rng, before);
        assert_eq!(game.participants_at(&Action::Train(0), &states)?.count(), 4);
        states[0] = 10100;
        states[1] = 10200;
        game.seat_house(&states, &mut rng)?;
        let setup = game.training_setup(&Action::IslandTrain, 3101, &states)?;
        assert_eq!(setup.facility, game.data.effects(&states, 3101, 0)?);
        let members = setup.participants;
        assert_eq!((members.count(), members.support_counts().1), (5, 5));
        game.seat_house(&Facilities::INITIAL, &mut rng)?;
        assert!(game.house.is_empty());
        Ok(())
    }

    #[test]
    fn ordinary_and_camp_effects_match_the_command_even_with_friendship() -> Result<()> {
        let mut game = test_game()?;
        let states = [10152, 10241, 10342, 10431, 10510, 10630];
        game.reset_distribution();
        game.base.distribution[0] = vec![0, 4];
        for slot in [0, 4] {
            set_bond(&mut game, slot, 80);
            game.persons[slot].is_hint = false;
        }
        for (day, command) in [(56, 101), (61, 3601)] {
            game.base.turn = day - 1;
            let setup = game.training_setup(&Action::Train(0), command, &states)?;
            assert_eq!(setup.participants.shining_facilities(), 1);
            assert_eq!(setup.facility, game.data.effects(&states, command, 1)?);
            assert_eq!(setup.participants.all_hints(), command == 3601);
            let expected: &[usize] = if command == 3601 { &[0, 4] } else { &[] };
            assert_eq!(setup.participants.hint_candidates(), expected);
        }
        Ok(())
    }

    #[test]
    fn island_checks_facilities_before_house_seats() -> Result<()> {
        let mut game = test_game()?;
        game.house = vec![game.persons.len()];
        let mut states = [10110, 10210, 10300, 10400, 10500, 10610];
        states.swap(0, 1);
        let error = game.participants_at(&Action::IslandTrain, &states).unwrap_err();
        assert_eq!(error.to_string(), "第 1 项训练的设施状态 10210 无效");
        states.swap(0, 1);
        let error = game.participants_at(&Action::IslandTrain, &states).unwrap_err();
        assert_eq!(error.to_string(), "海之家人头下标越界");
        Ok(())
    }

    #[test]
    fn skilled_speed_only_marks_and_collects_everyone_for_3601() -> Result<()> {
        let mut game = test_game()?;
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
                assert_eq!(members.hint_candidates(), marked);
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
            assert_eq!(speed.hint_candidates(), [0, 1]);
            let before = rng.clone();
            assert_eq!(speed.recipients(&mut rng), [0, 1]);
            assert_eq!(rng, before);
            let power = game.participants_at(&Action::Train(2), &states)?;
            assert_eq!(power.hint_candidates(), [2, 3]);
            assert_eq!(power.recipients(&mut rng).len(), 1);
        }
        Ok(())
    }

    #[test]
    fn taiwan_charm_applies_to_supports_but_not_staff_training_or_reviews() -> Result<()> {
        let mut game = test_game()?;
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
        let fixture = test_game()?;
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
        assert!(members.hint_candidates().contains(&actual[0]));
        for (slot, delta) in [13, 19, 19, 12, 12, 12].into_iter().enumerate() {
            assert_eq!(game.persons[slot].friendship, before[slot] + delta);
            assert_eq!(game.base.deck[slot].friendship, game.persons[slot].friendship);
        }
        Ok(())
    }
}

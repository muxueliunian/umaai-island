//! 游戏契约（`Game` / `TrainingValueSource`）
//!
//! 契约 trait 的 impl 必须整体落在同一文件；可拆的只有 inherent `impl`（见 AGENTS.md）。

use anyhow::{Result, bail, ensure};
use rand::Rng;
use rand::rngs::StdRng;
use umaai_core::gamedata::{ActionValue, EventData};
use umasim::game::base::BasePerson;
use umasim::game::{
    CardTrainingEffect, Game, StageId, SupportCard, Trainer, TrainingBasicTable, TrainingValueSource, Uma,
};

use super::{Action, IslandGame, Stage, TurnOutcome};
use crate::MAX_TURN;

impl TrainingValueSource for IslandGame {
    /// 五项普通训练的五级基础表。
    fn training_basic_table(&self) -> &TrainingBasicTable {
        &self.data.training_basic_value
    }
}

impl Game for IslandGame {
    type Person = BasePerson;
    type Action = Action;

    fn turn(&self) -> i32 {
        self.base.turn
    }

    fn max_turn(&self) -> i32 {
        MAX_TURN
    }

    fn rule_master(&self) -> Option<u64> {
        self.base.master()
    }

    fn set_rule_master(&mut self, master: u64) {
        // 引擎两轴 + 剧本自持的策略轴一起重置（底座入口叫 init_rule_streams，刻意不与契约同名）
        self.init_streams(master);
    }

    fn stage(&self) -> StageId {
        self.stage.into()
    }

    fn next(&mut self) -> bool {
        if self.construction.is_none()
            || self.career_failed()
            || (self.stage == Stage::Begin && self.outcome == TurnOutcome::Pending)
            || (self.stage == Stage::End && self.outcome != TurnOutcome::Settled)
        {
            return false;
        }
        if let Some(stage) = self.following_stage() {
            self.stage = stage;
        } else if self.turn < self.max_turn() {
            self.turn += 1;
            self.home = None;
            self.races.next_day();
            self.outcome = TurnOutcome::Pending;
            self.stage = Stage::Begin;
            // 新回合：两条引擎流与自持的策略流一起按 `(master, 新回合)` 重新派生（CRN 配对来源）
            self.base.reset_rule_streams();
            self.reset_strategy_stream();
        } else {
            return false;
        }
        true
    }

    fn run_stage<T: Trainer<Self>>(&mut self, trainer: &T, decision: &mut StdRng) -> Result<()> {
        ensure!(self.strategy.is_some(), "策略流缺失：应先调用 set_rule_master");
        self.stage_body(trainer, decision)
    }

    fn list_actions(&self) -> Result<Vec<Self::Action>> {
        match self.stage {
            Stage::Plan => {
                let plans = self
                    .progress()?
                    .plans(&self.data, self.day()?, self.rollout_fast_plan)?;
                Ok(plans.into_iter().map(Action::Plan).collect())
            }
            Stage::Train => self.turn_actions(),
            other => bail!("阶段 {other:?} 没有可选行动"),
        }
    }

    fn generate_events(&self, rng: &mut impl Rng) -> Vec<EventData> {
        self.begin_events(rng)
    }

    fn apply_event(&mut self, event: &EventData, choice: usize, rng: &mut impl Rng) -> Result<()> {
        self.resolve_event(event, choice, rng)
    }

    fn on_simulation_end<T: Trainer<Self>>(&mut self, _: &T, _: &mut StdRng) -> Result<()> {
        // T78 的奖励已在 End 完成。提前失败同样正常停局，但不得补发结局。
        ensure!(
            self.career_failed()
                || (self.turn() == MAX_TURN && self.stage == Stage::End && self.outcome == TurnOutcome::Settled),
            "模拟在育成结束前中断"
        );
        Ok(())
    }

    fn persons(&self) -> &[Self::Person] {
        &self.persons
    }

    fn persons_mut(&mut self) -> &mut [Self::Person] {
        &mut self.persons
    }

    fn init_persons(&mut self) -> Result<()> {
        // 卡组前缀固定，后加入的 PJ 仅追加至末尾。
        let persons: Vec<BasePerson> = self
            .base
            .deck
            .iter()
            .map(|card| {
                let mut person = BasePerson::try_from(card)?;
                if card.card_type == 5 && card.data.chara_id != 9049 {
                    person.person_type = umasim::game::PersonType::OtherFriend;
                }
                Ok(person)
            })
            .collect::<Result<Vec<_>>>()?;
        for person in persons {
            self.add_person(person);
        }
        self.add_person(BasePerson::yayoi());
        self.add_person(BasePerson::reporter());
        Ok(())
    }

    fn distribution(&self) -> &Vec<Vec<i32>> {
        &self.base.distribution
    }

    fn distribution_mut(&mut self) -> &mut Vec<Vec<i32>> {
        &mut self.base.distribution
    }

    fn absent_rate_drop(&self) -> i32 {
        self.base.absent_rate_drop
    }

    fn absent_weight(&self, person_index: usize) -> i32 {
        use umasim::game::PersonType::*;
        match self.persons.get(person_index).map(|p| p.person_type) {
            // 额外成员沿用支援卡基础权重，海之家出现率仅修正支援卡。
            Some(Npc) => 50,
            Some(Card) => 50 - self.base.absent_rate_drop,
            Some(Yayoi | Reporter) => 200,
            Some(ScenarioCard | OtherFriend | TeamCard) => 100 - self.base.absent_rate_drop,
            None => 0,
        }
    }

    fn deyilv(&mut self, person_index: i32) -> f32 {
        self.specialty_weight(person_index)
    }

    fn distribute_all(&mut self, rng: &mut impl Rng) -> Result<()> {
        self.distribute_roster(rng)
    }

    fn distribute_hint(&mut self, rng: &mut impl Rng) -> Result<()> {
        self.mark_hints(rng)
    }

    fn has_group_buff(&self) -> bool {
        self.base.friend.group_buff_turn > 0
    }

    fn train_level(&self, train: usize) -> usize {
        self.effective_level(train)
    }

    // 单份聚合卡面无法保留各原子在岛上逐项取整所需的信息，统一从可见面板重算。
    fn calc_training_value(&self, _: &CardTrainingEffect, train: usize) -> Result<ActionValue> {
        Ok(self.training_preview(&Action::Train(train.try_into()?))?.value())
    }

    fn calc_training_failure_rate(&self, _: &CardTrainingEffect, train: usize) -> Result<f32> {
        Ok(f32::from(
            self.training_preview(&Action::Train(train.try_into()?))?.failure_rate,
        ))
    }

    fn uma(&self) -> &Uma {
        &self.base.uma
    }

    fn uma_mut(&mut self) -> &mut Uma {
        &mut self.base.uma
    }

    fn deck(&self) -> &Vec<SupportCard> {
        &self.base.deck
    }
}

#[cfg(test)]
mod root_rng_tests {
    use anyhow::Context;
    use rand::{RngCore, SeedableRng};
    use umaai_core::gamedata::EventChoice;
    use umasim::search::FlatSearchGame;
    use umasim::trainer::RandomTrainer;

    use super::*;

    struct TrainSpeed;

    impl Trainer<IslandGame> for TrainSpeed {
        fn select_action(&self, _: &IslandGame, actions: &[Action], _: &mut StdRng) -> Result<usize> {
            actions
                .iter()
                .position(|a| *a == Action::Train(0))
                .context("缺少速度训练")
        }

        fn select_choice(&self, _: &IslandGame, _: &[Vec<EventChoice>], _: &mut StdRng) -> Result<usize> {
            Ok(0)
        }
    }

    fn training_root() -> Result<IslandGame> {
        let mut game = crate::game::test_game()?;
        game.run_stage(&RandomTrainer, &mut StdRng::seed_from_u64(7))?;
        assert!(game.next());
        for person in game.persons_mut() {
            person.is_hint = false;
        }
        Ok(game)
    }

    #[test]
    fn invalid_train_returns_error_without_changing_the_root() -> Result<()> {
        let mut game = training_root()?;
        game.set_rule_master(42);
        let before = game.clone();
        let error = game
            .apply_root_action(&Action::Train(5), &mut StdRng::seed_from_u64(7))
            .unwrap_err();
        assert!(error.to_string().contains("训练下标越界"));
        assert_eq!(game, before);
        Ok(())
    }

    #[test]
    fn deterministic_root_actions_require_strategy_but_do_not_draw() -> Result<()> {
        let mut root = training_root()?;
        root.uma.max_vital = 100;
        root.uma.vital = 80;
        let trainer = TrainSpeed;
        let mut decision = StdRng::seed_from_u64(7);
        let untouched = decision.clone();
        for action in [Action::Train(0), Action::Rest] {
            let mut missing = root.clone();
            missing.strategy = None;
            let initial = missing.clone();
            let err = missing.apply_root_action(&action, &mut decision).unwrap_err();
            assert!(err.to_string().contains("set_rule_master"));
            assert_eq!(missing, initial);

            let mut branch = root.fork_for_rollout(42);
            branch.strategy.as_mut().context("分支缺少策略流")?.next_u64();
            let before = branch.strategy;
            let mut live = branch.clone();
            branch.apply_root_action(&action, &mut decision)?;
            if action == Action::Rest {
                // 普通休息在 End 使用事件流结算，行动本身没有随机消耗。
                assert_eq!(branch.uma.vital, 80);
                assert!(branch.next());
                branch.run_stage(&trainer, &mut decision)?;
                assert_eq!(branch.uma.vital, 100);
            } else {
                live.run_stage(&trainer, &mut decision)?;
                assert_eq!(branch, live);
                assert_eq!(branch.train_level_count[0], 1);
            }
            assert_eq!(branch.strategy, before);
            assert_eq!(decision, untouched);
        }
        Ok(())
    }
}

//! 已核对的待选事件。按协议按钮号组装奖励，角色剧情须与当前育成角色对应。

use anyhow::{Context, Result, bail, ensure};
use umaai_core::Data;
use umaai_core::gamedata::ActionValue;
use umasim::game::Game;

use super::{Effect, EventInput, Gain, IslandGame, Stage};

enum Local<'a> {
    Guide,
    Shrine,
    Camp,
    Meal,
    Acupuncture(&'a [u32]),
    Errand,
    Chocolate,
    Lesson,
    Underdog,
    Survival,
    Weight,
}

impl EventInput {
    pub(super) fn trainee_story(&self, game: &IslandGame, suffix: u32) -> bool {
        self.support_card_id == 0
            && self
                .story_id
                .checked_sub(500_000_000)
                .is_some_and(|id| id / 1000 == game.uma.uma_id / 100 && id % 1000 == suffix)
    }

    pub(super) fn local_choices(&self, game: &IslandGame) -> Result<Option<Vec<Vec<Effect>>>> {
        let day = game.day()?;
        let (local, count) = match (self.event_id, self.story_id, self.support_card_id) {
            (211036, 400011023, 0) => {
                ensure!(day == 65 && game.stage == Stage::End, "魅力指南时点不符");
                (Local::Guide, 6)
            }
            (3002, _, _) if day == 49 && self.trainee_story(game, 102) => (Local::Shrine, 3),
            (3004, _, _) if day == 40 && self.trainee_story(game, 104) => (Local::Camp, 2),
            (7019, _, _) if self.trainee_story(game, 516) => (Local::Meal, 2),
            (7020, _, _) if self.trainee_story(game, 720) => (Local::Acupuncture(&self.learned), 5),
            (10000, 501011510, 0) if self.trainee_story(game, 510) => (Local::Errand, 2),
            (3332, 501029800, 0) if game.uma.uma_id == 102902 => (Local::Chocolate, 2),
            (3334, 501029802, 0) if game.uma.uma_id == 102902 => (Local::Lesson, 2),
            (20000, 801052002, 30019) => (Local::Underdog, 2),
            (10002, 830263002, 30263) => (Local::Survival, 2),
            (20000, 801013001, 30260) => (Local::Weight, 2),
            _ => return Ok(None),
        };
        ensure!(
            matches!(local, Local::Guide) || game.stage == Stage::Train,
            "行动前事件时点不符"
        );
        ensure!(self.choice_numbers.len() == count, "本地事件与实际按钮数不符");
        self.choice_numbers
            .iter()
            .map(|&n| local.button(game, self.story_id, self.support_card_id, n))
            .collect::<Result<Vec<_>>>()
            .map(Some)
    }
}

fn stats(status_pt: [i32; 6], vital: i32, motivation: i32) -> ActionValue {
    ActionValue {
        status_pt,
        vital,
        motivation,
        ..Default::default()
    }
}

fn plain(value: ActionValue) -> Result<Gain> {
    Gain::from_value(value, None, &[])
}

impl Local<'_> {
    fn button(&self, game: &IslandGame, story: u32, card: u32, number: u32) -> Result<Vec<Effect>> {
        let gain = match (self, number) {
            (Self::Guide, n) => guide(game, n)?,
            (Self::Shrine, 1..=3) => {
                let event = Data::get()?
                    .events
                    .story_events
                    .iter()
                    .find(|e| e.id == 4010)
                    .context("缺少新年参拜事件")?;
                let [row] = event
                    .choices
                    .get((number - 1) as usize)
                    .context("缺少参拜选项")?
                    .as_slice()
                else {
                    bail!("参拜选项不是固定奖励");
                };
                plain(row.value.clone())?
            }
            (Self::Camp, 1) => plain(stats([0, 0, 10, 0, 0, 0], 0, 0))?,
            (Self::Camp, 2) => plain(stats([0, 0, 0, 10, 0, 0], 0, 0))?,
            (Self::Meal, 1) => plain(stats([0, 0, 0, 0, 0, 5], 10, 0))?,
            (Self::Meal, 2) => {
                let success = plain(stats([0, 0, 0, 0, 0, 10], 30, 0))?;
                let mut failure = plain(stats([-5, 0, 5, 0, 0, 10], 30, 0))?;
                failure.condition(4)?;
                return Effect::success_failure(story, success, failure);
            }
            (Self::Acupuncture(learned), 1..=4) => return acupuncture(game, story, learned, number),
            (Self::Acupuncture(_), 5) => plain(stats([0; 6], 10, 0))?,
            (Self::Errand, 1) => plain(stats([5, 5, 0, 0, 0, 0], 0, 0))?,
            (Self::Errand, 2) => plain(stats([0, 0, 0, 0, 5, 0], 5, 0))?,
            (Self::Chocolate, 1) => {
                let mut gain = plain(stats([0; 6], 15, 2))?;
                gain.add_tip(201032, 1)?;
                gain
            }
            (Self::Chocolate, 2) => plain(stats([0, 0, 0, 0, 35, 0], 0, 0))?,
            (Self::Lesson, 1 | 2) => {
                let ordinary = if number == 1 {
                    plain(stats([0, 15, 0, 0, 0, 15], 0, 0))?
                } else {
                    let mut row = plain(stats([10, 0, 0, 0, 0, 0], 0, 0))?;
                    row.add_tip(202672, 2)?;
                    row
                };
                let mut charm = ordinary.clone();
                charm.condition(8)?;
                return Effect::success_failure(story, charm, ordinary);
            }
            (Self::Underdog | Self::Survival | Self::Weight, 1 | 2) => self.support(game, card, number)?,
            _ => bail!("剧情 {story} 的按钮编号 {number} 无效"),
        };
        Ok(vec![Effect::general(story, gain)])
    }

    fn support(&self, game: &IslandGame, card: u32, number: u32) -> Result<Gain> {
        let mut value = match (self, number) {
            (Self::Underdog, 1) => ActionValue::default(),
            (Self::Underdog, 2) => stats([0; 6], 10, 1),
            (Self::Survival, 1) => stats([0, 0, 10, 0, 0, 0], 0, 0),
            (Self::Survival, 2) => stats([0; 6], 10, 0),
            (Self::Weight, 1) => stats([0, 15, 0, 0, 0, 0], -10, 0),
            (Self::Weight, 2) => ActionValue {
                max_vital: 4,
                ..stats([0, 5, 0, 0, 0, 0], 0, 0)
            },
            _ => bail!("未收录的支援卡按钮 {number}"),
        };
        let target = game.person_index_of_card(card);
        if target.is_some() {
            value.friendship = 5;
        }
        let mut gain = Gain::from_value(value, target, &[])?;
        if matches!((self, number), (Self::Underdog, 1)) {
            gain.add_tip(200302, 1)?;
        }
        Ok(gain)
    }
}

fn guide(game: &IslandGame, number: u32) -> Result<Gain> {
    // 以育成角色和编组支援卡判断链接，不计剧情中登场的额外 PJ。
    let (chara, normal, rare) = match number {
        1 => (1031, 203112, 203111),
        2 => (1040, 202662, 202661),
        3 => (1027, 202452, 202451),
        4 => (1069, 203222, 203221),
        5 => (1021, 201611, 201612),
        6 => (9049, 200462, 200461),
        _ => bail!("魅力指南按钮编号 {number} 无效"),
    };
    let linked = game.uma.uma_id / 100 == chara || game.deck.iter().any(|card| card.data.chara_id == chara);
    let mut gain = Gain::default();
    gain.add_tip(if linked { rare } else { normal }, 1)?;
    Ok(gain)
}

fn acupuncture(game: &IslandGame, story: u32, learned: &[u32], number: u32) -> Result<Vec<Effect>> {
    let (success, failure) = match number {
        1 => {
            let mut bad = plain(stats([-15, -15, -15, -15, -15, 0], 0, -2))?;
            bad.condition(1)?;
            (plain(stats([20, 20, 20, 20, 20, 0], 0, 0))?, bad)
        }
        2 => {
            let mut skills = Gain::default();
            skills.learn(200352, learned)?;
            skills.learn(200382, learned)?;
            (skills, plain(stats([0; 6], -20, -2))?)
        }
        3 => {
            let mut health = plain(ActionValue {
                max_vital: 12,
                vital: 40,
                ..Default::default()
            })?;
            health.cure(game, 6)?;
            let mut bad = plain(stats([0; 6], -20, -2))?;
            bad.condition(6)?;
            (health, bad)
        }
        4 => {
            let mut charm = plain(stats([0; 6], 20, 1))?;
            charm.condition(8)?;
            (charm, plain(stats([0; 6], -10, -1))?)
        }
        _ => bail!("竹针师穴位编号 {number} 无效"),
    };
    Effect::success_failure(story, success, failure)
}

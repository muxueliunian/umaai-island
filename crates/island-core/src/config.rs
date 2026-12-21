//! 剧本配置段（`island_config.toml`）：schema、载入与覆盖层合并
//!
//! 复用引擎「默认层 + 覆盖层」的泛型解析（`OverlayConfig` / `parse_with_overlay`）：
//! 缺省字段沿用内建值，覆盖层逐字段合并，两层都严格拒绝未知键。
//! 根目录由宿主注入，本模块不写死路径。

use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use umaai::config::{OverlayConfig, parse_with_overlay};

mod inputs;
mod policy;

pub use inputs::{LearnedSkills, TuckerChoices};
pub(crate) use policy::PlanningWeights;
pub use policy::{IslandSearchConfig, IslandTrainerConfig};

/// 塔克的离线事件概率（整数百分比）与临时擅长率叠算方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct EventRules {
    pub(crate) unlock_low: u8,
    pub(crate) unlock_high: u8,
    pub(crate) repeat: u8,
    pub(crate) great: u8,
    pub(crate) multiply_specialty: bool,
}

impl Default for EventRules {
    fn default() -> Self {
        Self {
            unlock_low: 5,
            unlock_high: 50,
            repeat: 40,
            great: 10,
            multiply_specialty: true,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventOverlay {
    unlock_low: Option<u8>,
    unlock_high: Option<u8>,
    repeat: Option<u8>,
    great: Option<u8>,
    multiply_specialty: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChoicesOverlay {
    recover_on_unlock: Option<bool>,
    recover_on_third: Option<bool>,
    gain_development: Option<[bool; 5]>,
}

impl ChoicesOverlay {
    fn apply(self, choices: &mut TuckerChoices) {
        choices.recover_on_unlock = self.recover_on_unlock.unwrap_or(choices.recover_on_unlock);
        choices.recover_on_third = self.recover_on_third.unwrap_or(choices.recover_on_third);
        choices.gain_development = self.gain_development.unwrap_or(choices.gain_development);
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillsOverlay {
    speed: Option<u16>,
    acceleration: Option<u16>,
    recovery: Option<u16>,
}

impl SkillsOverlay {
    fn apply(self, skills: &mut LearnedSkills) {
        skills.speed = self.speed.unwrap_or(skills.speed);
        skills.acceleration = self.acceleration.unwrap_or(skills.acceleration);
        skills.recovery = self.recovery.unwrap_or(skills.recovery);
    }
}

impl EventRules {
    fn merge(&mut self, overlay: EventOverlay) {
        self.unlock_low = overlay.unlock_low.unwrap_or(self.unlock_low);
        self.unlock_high = overlay.unlock_high.unwrap_or(self.unlock_high);
        self.repeat = overlay.repeat.unwrap_or(self.repeat);
        self.great = overlay.great.unwrap_or(self.great);
        self.multiply_specialty = overlay.multiply_specialty.unwrap_or(self.multiply_specialty);
    }

    fn validate(self) -> Result<()> {
        for (name, value) in [
            ("unlock_low", self.unlock_low),
            ("unlock_high", self.unlock_high),
            ("repeat", self.repeat),
            ("great", self.great),
        ] {
            ensure!(value <= 100, "events.{name} 需要 0 至 100 之间的百分比");
        }
        Ok(())
    }
}

/// 剧本配置文件名（放在宿主注入的剧本配置根下）
pub const SCENARIO_CONFIG_FILE: &str = "island_config.toml";

/// 训练下标上限（0-4：速 / 耐 / 力 / 根 / 智）
const TRAIN_INDEX_MAX: usize = 4;

pub(crate) const DEFAULT_MIN_RACE_APTITUDE: u8 = 6;

/// 剧本专属配置段
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IslandConfig {
    /// 自选赛的场地和距离最低适性，1 至 8 对应 G 至 S，默认 6（B）。
    pub min_race_aptitude: u8,
    /// 兼容旧版轮训配置，启发式训练员不使用此顺序。
    pub(crate) sample_order: Vec<usize>,
    /// 手写基策与事件选择共用的估值权重。
    pub trainer: IslandTrainerConfig,
    /// 根节点搜索预算和风险参数。
    pub search: IslandSearchConfig,
    pub(crate) events: EventRules,
    pub(crate) tucker_choices: TuckerChoices,
    pub(crate) learned_skills: LearnedSkills,
}

impl Default for IslandConfig {
    fn default() -> Self {
        Self {
            min_race_aptitude: DEFAULT_MIN_RACE_APTITUDE,
            sample_order: (0..=TRAIN_INDEX_MAX).collect(),
            trainer: IslandTrainerConfig::default(),
            search: IslandSearchConfig::default(),
            events: EventRules::default(),
            tucker_choices: TuckerChoices::default(),
            learned_skills: LearnedSkills::default(),
        }
    }
}

/// 覆盖层：与默认层同构、字段全 `Option`（`None` = 沿用默认层）
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IslandConfigOverlay {
    min_race_aptitude: Option<u8>,
    sample_order: Option<Vec<usize>>,
    #[serde(default)]
    trainer: policy::TrainerOverlay,
    #[serde(default)]
    search: policy::SearchOverlay,
    #[serde(default)]
    events: EventOverlay,
    #[serde(default)]
    tucker_choices: ChoicesOverlay,
    #[serde(default)]
    learned_skills: SkillsOverlay,
}

impl OverlayConfig for IslandConfig {
    type Overlay = IslandConfigOverlay;

    fn apply_overlay(&mut self, overlay: Self::Overlay) {
        if let Some(minimum) = overlay.min_race_aptitude {
            self.min_race_aptitude = minimum;
        }
        if let Some(order) = overlay.sample_order {
            self.sample_order = order;
        }
        overlay.trainer.apply(&mut self.trainer);
        overlay.search.apply(&mut self.search);
        self.events.merge(overlay.events);
        overlay.tucker_choices.apply(&mut self.tucker_choices);
        overlay.learned_skills.apply(&mut self.learned_skills);
    }

    fn validate(&self) -> Result<()> {
        IslandConfig::validate(self)
    }
}

impl IslandConfig {
    /// 解析 TOML 文本（默认层 + 可选覆盖层；测试 / 内嵌场景复用）
    pub fn parse(base_toml: &str, overlay_toml: Option<&str>) -> Result<Self> {
        parse_with_overlay(base_toml, overlay_toml)
    }

    /// 载入：默认层文件 + 显式指定的覆盖层文件（给了就必须存在）
    pub fn load(base: impl AsRef<Path>, overlay: Option<&Path>) -> Result<Self> {
        let base = base.as_ref();
        let base_text =
            std::fs::read_to_string(base).with_context(|| format!("读取剧本配置失败: {}", base.display()))?;
        let overlay_text = match overlay {
            Some(path) => Some(
                std::fs::read_to_string(path).with_context(|| format!("读取剧本覆盖配置失败: {}", path.display()))?,
            ),
            None => None,
        };
        Self::parse(&base_text, overlay_text.as_deref()).with_context(|| format!("剧本配置来源: {}", base.display()))
    }

    /// 载入：默认层 + **约定覆盖层**（`<dir>/island_config.toml`，存在才合并）
    ///
    /// 与引擎 `Config::load_with_overlay_file` 同语义：覆盖层缺席不报错。
    pub fn load_with_overlay_file(base_dir: impl AsRef<Path>, dir: impl AsRef<Path>) -> Result<Self> {
        let overlay = dir.as_ref().join(SCENARIO_CONFIG_FILE);
        let overlay = overlay.exists().then_some(overlay);
        Self::load(base_dir.as_ref().join(SCENARIO_CONFIG_FILE), overlay.as_deref())
    }

    /// 校验合并后的估值、搜索、事件参数和旧版训练下标。
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (1..=8).contains(&self.min_race_aptitude),
            "min_race_aptitude 必须为 1 至 8"
        );
        self.trainer.validate()?;
        self.search.validate()?;
        self.events.validate()?;
        ensure!(!self.sample_order.is_empty(), "sample_order 不能为空");
        for &index in &self.sample_order {
            ensure!(
                index <= TRAIN_INDEX_MAX,
                "sample_order 训练下标越界: {index}（应为 0-{TRAIN_INDEX_MAX}）"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_base_ok() {
        let cfg = IslandConfig::parse("sample_order = [0, 1, 2, 3, 4]", None).expect("默认层应可解析");
        assert_eq!(cfg.sample_order, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn overlay_replaces_list() {
        let cfg = IslandConfig::parse("sample_order = [0, 1, 2, 3, 4]", Some("sample_order = [4, 3]"))
            .expect("覆盖层应可合并");
        assert_eq!(cfg.sample_order, vec![4, 3]);
    }

    #[test]
    fn event_overlay_changes_only_selected_probabilities() -> Result<()> {
        let base = "sample_order = [0]\n[events]\nunlock_low = 12\nmultiply_specialty = false";
        let cfg = IslandConfig::parse(base, Some("[events]\nrepeat = 100\nunlock_high = 0"))?;
        assert_eq!(cfg.events.unlock_low, 12);
        assert_eq!(cfg.events.unlock_high, 0);
        assert_eq!(cfg.events.repeat, 100);
        assert_eq!(cfg.events.great, 10);
        assert!(!cfg.events.multiply_specialty);
        assert!(IslandConfig::parse(base, Some("[events]\ngreat = 101")).is_err());
        assert!(IslandConfig::parse(base, Some("[events]\nunknown = 1")).is_err());
        Ok(())
    }

    #[test]
    fn event_choices_and_learned_skills_overlay_one_key_at_a_time() -> Result<()> {
        let base = "sample_order=[0]\n[tucker_choices]\nrecover_on_unlock=true\n[learned_skills]\nspeed=3";
        let overlay = "[tucker_choices]\nrecover_on_third=true\n[learned_skills]\nrecovery=2";
        let cfg = IslandConfig::parse(base, Some(overlay))?;
        assert!(cfg.tucker_choices.recover_on_unlock && cfg.tucker_choices.recover_on_third);
        assert_eq!(cfg.tucker_choices.gain_development, [true; 5]);
        assert_eq!(cfg.learned_skills, LearnedSkills::new(3, 0, 2));
        assert!(IslandConfig::parse(base, Some("[learned_skills]\nspeed=-1")).is_err());
        assert!(IslandConfig::parse(base, Some("[tucker_choices]\ngain_development=[true]")).is_err());
        Ok(())
    }

    #[test]
    fn unknown_key_rejected() {
        let err = IslandConfig::parse("sample_orders = [0]", None).unwrap_err();
        assert!(err.to_string().contains("解析默认配置失败"));
    }

    #[test]
    fn out_of_range_index_rejected() {
        assert!(IslandConfig::parse("sample_order = [5]", None).is_err());
    }

    #[test]
    fn repository_and_minimal_configs_use_the_same_policy_defaults() -> Result<()> {
        let path = crate::testing::data_dir().join(SCENARIO_CONFIG_FILE);
        let defaults = IslandConfig::default();
        assert_eq!(IslandConfig::load(path, None)?, defaults);
        assert_eq!(IslandConfig::parse("", None)?, defaults);
        assert_eq!(IslandConfig::parse("sample_order=[0]", None)?.trainer, defaults.trainer);
        assert_eq!(defaults.trainer.pt_favor_rate, 1.0);
        assert_eq!(defaults.trainer.hint_weight, 0.021664216788718216);
        assert_eq!(defaults.trainer.skilled_weight, 0.025157036155054158);
        assert_eq!(defaults.trainer.house_upgrade_weight, 0.3229720253812548);
        assert_eq!(defaults.search.pt_favor_rate, None);
        assert!(!defaults.search.darc_enabled);
        let engine = umaai::Config::load_from_data_root(crate::testing::data_dir(), None)?;
        assert_eq!(engine.search.search_n, defaults.search.search_n);
        assert_eq!(engine.search.pt_favor_rate, defaults.trainer.pt_favor_rate);
        Ok(())
    }

    #[test]
    fn original_weights_reproduce_facility_values_bit_for_bit() -> Result<()> {
        use crate::data::{Facilities, Upgrade};

        let data = crate::IslandData::load(crate::testing::data_dir())?;
        let graph = data.facilities();
        let mut states = Facilities::INITIAL.to_vec();
        let mut checked = 0;
        let original = IslandTrainerConfig {
            hint_weight: 0.4,
            skilled_weight: 0.4,
            house_upgrade_weight: 1.0,
            ..Default::default()
        };
        while let Some(state) = states.pop() {
            let slot = graph.slot(state)?;
            states.extend(graph.upgrades(state)?.iter().map(Upgrade::target));
            let level = f64::from(state / 10 % 10);
            for count in 0..=6 {
                let mut counts = [0; 7];
                counts[slot] = count;
                let actual = PlanningWeights::new(&original, &counts).facility(slot, state);
                let expected = if level == 0.0 {
                    0.0
                } else if slot == 5 {
                    6.0 + 3.2 * (level - 1.0)
                } else {
                    let branch = match state % 10 {
                        1 => 0.55,
                        2 => 0.4,
                        _ => 0.0,
                    };
                    let training = 1.0 + 0.25 * f64::from(count);
                    (2.0 + 0.8 * (level - 1.0) + branch * (level - 2.0)) * training
                };
                assert_eq!(actual.to_bits(), expected.to_bits(), "state={state} count={count}");
            }
            checked += 1;
        }
        assert_eq!(checked, 49);
        Ok(())
    }

    #[test]
    fn hint_and_skilled_weights_are_independent() -> Result<()> {
        let defaults = PlanningWeights::new(&IslandTrainerConfig::default(), &[0; 7]);
        let hint = IslandConfig::parse("", Some("trainer.hint_weight=0.0"))?.trainer;
        assert_eq!(hint.hint_weight, 0.0);
        assert_eq!(PlanningWeights::new(&hint, &[0; 7]), defaults);

        let trainer = IslandConfig::parse("", Some("trainer.skilled_weight=1.0"))?.trainer;
        assert_eq!(trainer.hint_weight, IslandTrainerConfig::default().hint_weight);
        let skilled = PlanningWeights::new(&trainer, &[0; 7]);
        for state in [10100, 10110, 10120, 10131, 10141, 10151] {
            assert_eq!(skilled.facility(0, state), defaults.facility(0, state));
        }
        for state in [10132, 10142, 10152] {
            assert!(skilled.facility(0, state) > defaults.facility(0, state));
        }
        assert_eq!(skilled.facility(5, 10630), defaults.facility(5, 10630));
        Ok(())
    }

    #[test]
    fn house_weight_scales_only_upgrades_after_opening() -> Result<()> {
        let defaults = PlanningWeights::new(&IslandTrainerConfig::default(), &[0; 7]);
        for factor in [0.0, 0.5, 3.0] {
            let overlay = format!("trainer.house_upgrade_weight={factor:?}");
            let trainer = IslandConfig::parse("trainer.skilled_weight=0.0", Some(&overlay))?.trainer;
            assert_eq!(trainer.skilled_weight, 0.0);
            let weights = PlanningWeights::new(&trainer, &[0; 7]);
            assert_eq!(weights.facility(5, 10600), 0.0);
            assert_eq!(weights.facility(5, 10610), 6.0);
            assert_eq!(weights.facility(5, 10620), 6.0 + 3.2 * factor);
            assert_eq!(weights.facility(5, 10630), 6.0 + 6.4 * factor);
            assert_eq!(weights.facility(0, 10131), defaults.facility(0, 10131));
        }
        Ok(())
    }

    #[test]
    fn policy_overlay_preserves_unmentioned_fields_at_each_level() -> Result<()> {
        let base = "[trainer]\npt_favor_rate=1.2\n[search]\nplan_coarse_keep=8\npt_favor_rate=1.1\n\
                    [search.risk]\nalpha=0.25\nmin_turn=2";
        let overlay = "[trainer]\nstatus_weights=[2.0,1.0,1.0,1.0,1.0]\nticket_weight=0.0\n\
                       [search]\nsearch_n=0\nplan_coarse_n=1\ndarc_enabled=false\n[search.risk]\nmin_turn=78";
        let cfg = IslandConfig::parse(base, Some(overlay))?;
        assert_eq!(cfg.trainer.pt_favor_rate, 1.2);
        assert_eq!(cfg.trainer.status_weights, [2.0, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(cfg.trainer.ticket_weight, 0.0);
        assert_eq!(cfg.search.search_n, 0);
        assert_eq!(cfg.search.plan_coarse_n, 1);
        assert_eq!(cfg.search.plan_coarse_keep, 8);
        assert!(!cfg.search.darc_enabled);
        assert_eq!(cfg.search.pt_favor_rate, Some(1.1));
        assert_eq!(cfg.search.risk.alpha, 0.25);
        assert_eq!(cfg.search.risk.min_turn, 78);
        Ok(())
    }

    #[test]
    fn race_cutoff_defaults_to_b_and_accepts_the_full_range() -> Result<()> {
        assert_eq!(IslandConfig::parse("", None)?.min_race_aptitude, 6);
        let cfg = IslandConfig::parse("min_race_aptitude=8", Some("min_race_aptitude=1"))?;
        assert_eq!(cfg.min_race_aptitude, 1);
        Ok(())
    }

    #[test]
    fn valid_overlay_cannot_hide_invalid_planning_defaults() {
        let overlay = "trainer.skilled_weight=0.4\ntrainer.house_upgrade_weight=1.0";
        for base in ["trainer.skilled_weight=nan", "trainer.house_upgrade_weight=3.01"] {
            assert!(IslandConfig::parse(base, Some(overlay)).is_err(), "{base}");
        }
    }

    #[test]
    fn invalid_policy_parameters_are_rejected_in_both_layers() {
        for text in [
            "min_race_aptitude=0",
            "min_race_aptitude=9",
            "trainer.extra=1",
            "search.extra=1",
            "search.risk.extra=1",
            "trainer.status_weights=[1.0]",
            "trainer.status_weights=[1.0,1.0,nan,1.0,1.0]",
            "trainer.cap_discount=1.01",
            "trainer.hint_weight=-0.1",
            "trainer.skilled_weight=-0.1",
            "trainer.skilled_weight=1.01",
            "trainer.skilled_weight=nan",
            "trainer.skilled_weight=inf",
            "trainer.skilled_weight=-inf",
            "trainer.house_upgrade_weight=-0.1",
            "trainer.house_upgrade_weight=3.01",
            "trainer.house_upgrade_weight=nan",
            "trainer.house_upgrade_weight=inf",
            "trainer.house_upgrade_weight=-inf",
            "trainer.pt_favor_rate=0.0",
            "trainer.vital_curve=inf",
            "trainer.failure_penalty=-1.0",
            "search.search_n=-1",
            "search.pt_favor_rate=nan",
            "search.pt_favor_rate=0.0",
            "search.plan_coarse_keep=0",
            "search.plan_coarse_n=0",
            "search.risk.min_turn=79",
            "search.risk.alpha=0.0",
            "search.risk.lambda_max=1.1",
        ] {
            assert!(IslandConfig::parse(text, None).is_err(), "{text}");
            assert!(IslandConfig::parse("", Some(text)).is_err(), "{text}");
        }
    }
}

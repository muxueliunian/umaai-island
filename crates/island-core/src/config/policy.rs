//! 基策、建设计划粗筛与 RACE 的配置和逐字段覆盖。

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use umasim::search::RiskConfig;

/// 以终局评分为基准的局面与动作估值权重。
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IslandTrainerConfig {
    /// 速、耐、力、根、智的边际评分倍率。
    pub status_weights: [f64; 5],
    /// 接近属性上限时保留的边际收益比例。
    pub cap_discount: f64,
    /// 技能 Pt 折算为评分后的偏好倍率。
    pub pt_favor_rate: f64,
    /// 体力的边际分值。
    pub vital_weight: f64,
    /// 超过 50 体力后，余下训练可用的至多 40 点体力储备的边际倍率。
    pub vital_curve: f64,
    /// 每级干劲的分值。
    pub motivation_weight: f64,
    /// 支援卡牵绊的边际分值。
    pub bond_weight: f64,
    /// 灵感折算收益保留的比例。
    pub hint_weight: f64,
    /// 训练设施熟练路线的每级收益系数，取值 0 至 1。
    #[serde(deserialize_with = "read_skilled")]
    pub skilled_weight: f64,
    /// 海之家从 Lv2 起的升级收益倍率，取值 0 至 3。
    #[serde(deserialize_with = "read_house_upgrade")]
    pub house_upgrade_weight: f64,
    /// 发展 Pt 达标进度的分值系数。
    pub development_weight: f64,
    /// 设施升级的长期收益系数。
    pub facility_weight: f64,
    /// 每张岛训券的库存价值基数。
    pub ticket_weight: f64,
    /// 塔克牵绊与外出进度的分值系数。
    pub tucker_weight: f64,
    /// 按训练失败概率折算的额外扣分。
    pub failure_penalty: f64,
}

impl Default for IslandTrainerConfig {
    fn default() -> Self {
        Self {
            status_weights: [1.0; 5],
            cap_discount: 0.1534748016150485,
            pt_favor_rate: 1.0,
            vital_weight: 6.298822939202844,
            vital_curve: 2.1959250816487783,
            motivation_weight: 173.1577250502142,
            bond_weight: 5.407448424509966,
            hint_weight: 0.021664216788718216,
            skilled_weight: 0.025157036155054158,
            house_upgrade_weight: 0.3229720253812548,
            development_weight: 1.0302249886644752,
            facility_weight: 104.76724612747734,
            ticket_weight: 246.37157680093392,
            tucker_weight: 3.9910744260174864,
            failure_penalty: 139.33746569436286,
        }
    }
}

/// 推演直构与基策比较设施时共用的相对收益，已按卡组擅长人数折算。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanningWeights {
    training: [f64; 5],
    skilled: f64,
    house_upgrade: f64,
}

impl PlanningWeights {
    pub(crate) fn new(config: &IslandTrainerConfig, counts: &[i32; 7]) -> Self {
        Self {
            training: std::array::from_fn(|i| config.status_weights[i] * (1.0 + 0.25 * f64::from(counts[i]))),
            skilled: config.skilled_weight,
            house_upgrade: config.house_upgrade_weight,
        }
    }

    /// 首级开通参训位置。海之家首级提供屋内席位，后续覆盖全队。
    pub(crate) fn facility(&self, slot: usize, state: u16) -> f64 {
        let level = f64::from(state / 10 % 10);
        if level == 0.0 {
            return 0.0;
        }
        if slot == 5 {
            return 6.0 + 3.2 * (level - 1.0) * self.house_upgrade;
        }
        let branch = match state % 10 {
            1 => 0.55,
            2 => self.skilled,
            _ => 0.0,
        };
        (2.0 + 0.8 * (level - 1.0) + branch * (level - 2.0)) * self.training[slot]
    }
}

const SKILLED_MAX: f64 = 1.0;
const HOUSE_UPGRADE_MAX: f64 = 3.0;

fn check_weight(key: &str, value: f64, max: f64) -> Result<f64> {
    ensure!((0.0..=max).contains(&value), "trainer.{key} 应在 [0, {max}]");
    Ok(value)
}

// 在覆盖合并前检查默认层，避免同名覆盖掩盖非法值。
fn read_skilled<'de, D: serde::Deserializer<'de>>(de: D) -> Result<f64, D::Error> {
    check_weight("skilled_weight", f64::deserialize(de)?, SKILLED_MAX).map_err(serde::de::Error::custom)
}

fn read_house_upgrade<'de, D: serde::Deserializer<'de>>(de: D) -> Result<f64, D::Error> {
    check_weight("house_upgrade_weight", f64::deserialize(de)?, HOUSE_UPGRADE_MAX).map_err(serde::de::Error::custom)
}

fn validate_rate(section: &str, rate: f64) -> Result<()> {
    ensure!(rate.is_finite() && rate > 0.0, "{section}.pt_favor_rate 应为有限正数");
    Ok(())
}

impl IslandTrainerConfig {
    pub(super) fn validate(&self) -> Result<()> {
        validate_rate("trainer", self.pt_favor_rate)?;
        for (index, weight) in self.status_weights.iter().enumerate() {
            ensure!(
                weight.is_finite() && *weight >= 0.0,
                "trainer.status_weights[{index}] 应为有限非负数"
            );
        }
        for (key, value, max) in [
            ("cap_discount", self.cap_discount, 1.0),
            ("hint_weight", self.hint_weight, 1.0),
            ("skilled_weight", self.skilled_weight, SKILLED_MAX),
            ("house_upgrade_weight", self.house_upgrade_weight, HOUSE_UPGRADE_MAX),
        ] {
            check_weight(key, value, max)?;
        }
        for (key, value) in [
            ("vital_weight", self.vital_weight),
            ("vital_curve", self.vital_curve),
            ("motivation_weight", self.motivation_weight),
            ("bond_weight", self.bond_weight),
            ("development_weight", self.development_weight),
            ("facility_weight", self.facility_weight),
            ("ticket_weight", self.ticket_weight),
            ("tucker_weight", self.tucker_weight),
            ("failure_penalty", self.failure_penalty),
        ] {
            ensure!(value.is_finite() && value >= 0.0, "trainer.{key} 应为有限非负数");
        }
        Ok(())
    }
}

/// RACE 终局推演预算与 D-ARC 排序参数。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IslandSearchConfig {
    /// 每候选的推演次数，零表示仅用手写基策。
    pub search_n: usize,
    /// 搜索独用的技能 Pt 偏好，缺省时继承基策。
    pub pt_favor_rate: Option<f64>,
    /// 建设计划粗筛时每候选的推演次数。
    pub plan_coarse_n: usize,
    /// 粗筛后进入精搜的计划数上限。
    pub plan_coarse_keep: usize,
    /// 是否启用 D-ARC 风险排序。
    pub darc_enabled: bool,
    /// D-ARC 风险预算及门控参数。
    pub risk: RiskConfig,
}

impl Default for IslandSearchConfig {
    fn default() -> Self {
        Self {
            search_n: 1024,
            pt_favor_rate: None,
            plan_coarse_n: 16,
            plan_coarse_keep: 24,
            darc_enabled: false,
            risk: RiskConfig::default(),
        }
    }
}

impl IslandSearchConfig {
    pub(super) fn validate(&self) -> Result<()> {
        if let Some(rate) = self.pt_favor_rate {
            validate_rate("search", rate)?;
        }
        ensure!(self.plan_coarse_n > 0, "search.plan_coarse_n 必须大于零");
        ensure!(self.plan_coarse_keep > 0, "search.plan_coarse_keep 必须大于零");
        self.risk.validate(crate::MAX_TURN + 1).context("search.risk 参数无效")
    }
}

// 将覆盖字段与写回目标绑定在同一份清单，避免已解析的字段在合并时遗漏。
macro_rules! field_overlay {
    ($overlay:ident => $target:ty { $($field:ident: $ty:ty),+ $(,)? }) => {
        #[derive(Debug, Default, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct $overlay {
            $($field: Option<$ty>,)+
        }

        impl $overlay {
            pub(super) fn apply(self, target: &mut $target) {
                $(if let Some(value) = self.$field {
                    target.$field = value;
                })+
            }
        }
    };
}

field_overlay!(TrainerOverlay => IslandTrainerConfig {
    status_weights: [f64; 5],
    cap_discount: f64,
    pt_favor_rate: f64,
    vital_weight: f64,
    vital_curve: f64,
    motivation_weight: f64,
    bond_weight: f64,
    hint_weight: f64,
    skilled_weight: f64,
    house_upgrade_weight: f64,
    development_weight: f64,
    facility_weight: f64,
    ticket_weight: f64,
    tucker_weight: f64,
    failure_penalty: f64,
});

field_overlay!(RiskOverlay => RiskConfig {
    alpha: f64,
    lambda_max: f64,
    k: f64,
    z0: f64,
    z_cut: f64,
    lambda_eps: f64,
    delta_ratio: f64,
    delta_floor: f64,
    mu: f64,
    min_turn: i32,
});

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchOverlay {
    search_n: Option<usize>,
    pt_favor_rate: Option<f64>,
    plan_coarse_n: Option<usize>,
    plan_coarse_keep: Option<usize>,
    darc_enabled: Option<bool>,
    #[serde(default)]
    risk: RiskOverlay,
}

impl SearchOverlay {
    pub(super) fn apply(self, search: &mut IslandSearchConfig) {
        search.search_n = self.search_n.unwrap_or(search.search_n);
        search.pt_favor_rate = self.pt_favor_rate.or(search.pt_favor_rate);
        search.plan_coarse_n = self.plan_coarse_n.unwrap_or(search.plan_coarse_n);
        search.plan_coarse_keep = self.plan_coarse_keep.unwrap_or(search.plan_coarse_keep);
        search.darc_enabled = self.darc_enabled.unwrap_or(search.darc_enabled);
        self.risk.apply(&mut search.risk);
    }
}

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
            cap_discount: 0.25,
            pt_favor_rate: 1.0,
            vital_weight: 3.0,
            vital_curve: 1.5,
            motivation_weight: 100.0,
            bond_weight: 4.0,
            hint_weight: 0.4,
            development_weight: 1.2,
            facility_weight: 100.0,
            ticket_weight: 200.0,
            tucker_weight: 5.0,
            failure_penalty: 250.0,
        }
    }
}

/// 推演直构与基策比较设施时共用的相对收益，已按卡组擅长人数折算。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlanningWeights {
    training: [f64; 5],
    hint: f64,
}

impl PlanningWeights {
    pub(crate) fn new(config: &IslandTrainerConfig, counts: &[i32; 7]) -> Self {
        Self {
            training: std::array::from_fn(|i| config.status_weights[i] * (1.0 + 0.25 * f64::from(counts[i]))),
            hint: config.hint_weight,
        }
    }

    /// 首级开通参训位置。海之家首级提供屋内席位，后续覆盖全队。
    pub(crate) fn facility(&self, slot: usize, state: u16) -> f64 {
        let level = f64::from(state / 10 % 10);
        if level == 0.0 {
            return 0.0;
        }
        if slot == 5 {
            return 6.0 + 3.2 * (level - 1.0);
        }
        let branch = match state % 10 {
            1 => 0.55,
            2 => self.hint,
            _ => 0.0,
        };
        (2.0 + 0.8 * (level - 1.0) + branch * (level - 2.0)) * self.training[slot]
    }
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
        for (key, value) in [("cap_discount", self.cap_discount), ("hint_weight", self.hint_weight)] {
            ensure!((0.0..=1.0).contains(&value), "trainer.{key} 应在 [0, 1]");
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
            search_n: 32,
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

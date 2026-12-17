//! 训练下层收益与失败率的十进制计算和取整。

use anyhow::{Context, Result, ensure};

/// 计算未封顶的下层收益。成长、各项友情、训练效果、人数和海之家均传百分数增量，
/// 心情传最终千分比。每项友情单独相乘，至多十二项。负基础值、负倍率或数值溢出时报错。
pub(super) fn lower(
    base: i32,
    growth: i32,
    friendship: &[i32],
    training: i32,
    heads: i32,
    house: i32,
    mood: i32,
) -> Result<i32> {
    ensure!(friendship.len() <= 12, "友情效果超过十二项");
    let mut value = Decimal {
        coefficient: u128::try_from(base).context("训练基础值不能为负")?,
        exponent: 0,
    };
    for percent in [growth].into_iter().chain(friendship.iter().copied()).chain([training]) {
        value.percent(percent)?;
    }
    value.truncate_six();
    for percent in [heads, house] {
        value.percent(percent)?;
        value.truncate_six();
    }
    value.multiply(u128::try_from(mood).context("心情倍率不能为负")?, 3)?;
    value.round_five_then_floor()
}

// 数值 = coefficient × 10^exponent。只在指定边界丢弃低位，保留小于 1 的数的有效数字。
struct Decimal {
    coefficient: u128,
    exponent: i32,
}

impl Decimal {
    fn percent(&mut self, increment: i32) -> Result<()> {
        if increment == 0 {
            return Ok(());
        }
        let factor = u128::try_from(100 + i64::from(increment)).context("训练倍率不能为负")?;
        self.multiply(factor, 2)
    }

    fn multiply(&mut self, factor: u128, places: i32) -> Result<()> {
        self.coefficient = self.coefficient.checked_mul(factor).context("训练倍率乘积溢出")?;
        self.exponent -= places;
        Ok(())
    }

    fn truncate_six(&mut self) {
        if self.coefficient >= 1_000_000 {
            let shift = self.coefficient.ilog10() - 5;
            self.coefficient /= 10_u128.pow(shift);
            self.exponent += shift as i32;
        }
    }

    fn round_five_then_floor(mut self) -> Result<i32> {
        if self.coefficient >= 100_000 {
            let shift = self.coefficient.ilog10() - 4;
            let unit = 10_u128.pow(shift);
            // 分开算商和余数，避免为四舍五入给大数加上半个单位。
            self.coefficient = self.coefficient / unit + u128::from(self.coefficient % unit >= unit / 2);
            self.exponent += shift as i32;
        }
        let scale = 10_u128
            .checked_pow(self.exponent.unsigned_abs())
            .context("训练数量级溢出")?;
        let whole = if self.exponent < 0 {
            self.coefficient / scale
        } else {
            self.coefficient.checked_mul(scale).context("训练收益溢出")?
        };
        i32::try_from(whole).context("训练收益超出 i32")
    }
}

/// 以十分之一体力为单位传入阈值。基础失败率限制在 0–99%，各项下降百分数连乘后
/// 向上取整，再加偏差并限制到 0–100%。体力、阈值须非负，各项下降以万分数输入，范围为 0–10000。
pub(super) fn failure(vital: i32, threshold: i32, drops: &[i32], bias: i32) -> Result<u8> {
    ensure!(vital >= 0 && threshold >= 0, "体力和失败率阈值不能为负");
    let vital = i64::from(vital);
    let gap = (i64::from(threshold) - 10 * vital).max(0);
    let raw = (100 - vital).max(0) * gap;
    let mut numerator = u128::try_from(raw.min(99 * 400))?;
    let mut denominator = 400_u128;
    for &drop in drops {
        ensure!((0..=10_000).contains(&drop), "失败率下降万分数越界 {drop}");
        if drop == 0 || numerator == 0 {
            continue;
        }
        numerator = numerator
            .checked_mul((10_000 - drop) as u128)
            .context("失败率分子溢出")?;
        denominator = denominator.checked_mul(10_000).context("失败率分母溢出")?;
    }
    let rounded = i64::try_from(numerator.div_ceil(denominator))?;
    Ok((rounded + i64::from(bias)).clamp(0, 100) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendship_factors_are_separate_and_keep_precision_until_training() -> Result<()> {
        assert_eq!(lower(50, 0, &[20, 10], 0, 0, 0, 1000)?, 66);
        assert_eq!(lower(50, 0, &[30], 0, 0, 0, 1000)?, 65);
        assert_eq!(lower(36, 10, &[28, 11], 26, 10, 15, 1260)?, 113);
        let twelve = [30, 15, 30, 15, 30, 15, 30, 15, 30, 15, 30, 15];
        assert_eq!(lower(50, 30, &twelve, 125, 30, 25, 1360)?, 3608);
        Ok(())
    }

    #[test]
    fn each_truncation_and_the_final_half_unit_affect_the_integer() -> Result<()> {
        // 三例依次省略训练、人数、海之家后的六位截断，会各多 1。
        assert_eq!(lower(29, 15, &[34, 29, 22], 44, 19, 10, 1320)?, 174);
        assert_eq!(lower(34, 15, &[35, 10, 15], 22, 31, 15, 1320)?, 161);
        assert_eq!(lower(11, 20, &[17, 23, 10], 28, 33, 15, 1320)?, 53);
        // 20.1 × 0.995 = 19.9995，五位四舍五入进位到 20。
        assert_eq!(lower(15, 34, &[], 0, 0, 0, 995)?, 20);
        assert_eq!(lower(15, 34, &[], 0, 0, 0, 994)?, 19);
        assert_eq!(lower(1_234_567, 0, &[], 0, 0, 0, 1000)?, 1_234_600);
        assert_eq!(lower(0, 0, &[], 0, 0, 0, 1000)?, 0);
        assert_eq!(lower(1, -50, &[], 0, 0, 0, 1000)?, 0);
        Ok(())
    }

    #[test]
    fn failure_caps_before_drops_then_rounds_once_and_adds_bias() -> Result<()> {
        assert_eq!(failure(52, 520, &[], 0)?, 0);
        assert_eq!(failure(52, 521, &[], 0)?, 1);
        assert_eq!(failure(104, 520, &[], 0)?, 0);
        assert_eq!(failure(48, 520, &[], 0)?, 6);
        assert_eq!(failure(48, 520, &[500], 0)?, 5);
        assert_eq!(failure(29, 520, &[2890], 0)?, 30);
        assert_eq!(failure(0, 520, &[], 0)?, 99);
        assert_eq!(failure(0, 520, &[2000, 1000], -2)?, 70);
        assert_eq!(failure(0, 520, &[10000], 3)?, 3);
        assert_eq!(failure(0, 520, &[], i32::MAX)?, 100);
        assert_eq!(failure(0, 520, &[], i32::MIN)?, 0);
        Ok(())
    }

    #[test]
    fn rejects_invalid_factors_and_overflow() {
        assert!(lower(-1, 0, &[], 0, 0, 0, 1000).is_err());
        assert!(lower(1, 0, &[0; 13], 0, 0, 0, 1000).is_err());
        assert!(lower(1, 0, &[-101], 0, 0, 0, 1000).is_err());
        assert!(lower(1, 0, &[], 0, 0, 0, -1).is_err());
        assert!(lower(1, 0, &[i32::MAX; 12], 0, 0, 0, 1000).is_err());
        assert!(lower(i32::MAX, 100, &[], 0, 0, 0, 1000).is_err());
        assert!(failure(-1, 520, &[], 0).is_err());
        assert!(failure(0, -1, &[], 0).is_err());
        assert!(failure(0, 520, &[-1], 0).is_err());
        assert!(failure(52, 520, &[10001], 0).is_err());
    }
}

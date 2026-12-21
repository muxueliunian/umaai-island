//! 将每个按钮的各个结果分别转换成小黑板文字。

use anyhow::Result;
use island_core::game::restore::{EventGain, EventOutcome};
use umaai_core::{Data, Ill, UmaFlags};

fn limited(name: &str, amount: i32, actual: i32) -> String {
    match actual {
        n if n == amount => format!("{name}{amount:+}"),
        0 if amount > 0 => format!("{name}{amount:+}〔已满〕"),
        _ => format!("{name}{amount:+}〔实{actual:+}〕"),
    }
}

fn condition_names(flags: &UmaFlags) -> String {
    let ill = flags.ill;
    let mut names = Vec::new();
    for (active, name) in [
        (flags.qiezhe, "切者"),
        (flags.aijiao, "爱娇"),
        (flags.good_trainer, "练习上手○"),
        (ill.contains(Ill::NIGHT), "熬夜"),
        (ill.contains(Ill::LAZY), "懒惰成性"),
        (ill.contains(Ill::SKIN), "皮肤粗糙"),
        (ill.contains(Ill::FAT), "变胖"),
        (ill.contains(Ill::HEADACHE), "偏头痛"),
        (flags.bad_trainer || ill.contains(Ill::BAD_TRAINER), "练习下手"),
        (ill.contains(Ill::UNKNOWN), "未知病"),
        (ill.contains(Ill::ANY), "任意病"),
    ] {
        if active {
            names.push(name.to_owned());
        }
    }
    for (count, name) in [
        (flags.positive_thinking_count, "正向思考"),
        (flags.lucky_count, "幸运体质"),
        (flags.refresh_mind, "休息的心得"),
    ] {
        if count == 1 {
            names.push(name.to_owned());
        } else if count > 1 {
            names.push(format!("{name}×{count}"));
        }
    }
    names.join("、")
}

fn skill_name(id: u32) -> Result<String> {
    let key = id.to_string();
    Ok(Data::get()?
        .text
        .get("47")
        .and_then(|names| names.get(&key))
        .cloned()
        .unwrap_or(key))
}

fn describe(outcome: &EventOutcome) -> Result<String> {
    let mut parts = Vec::new();
    for gain in outcome {
        let text = match gain {
            EventGain::Tip { id, rarity, levels, added } => {
                let label = if *rarity == 2 { "金技能灵感" } else { "灵感" };
                format!("{} {}", skill_name(*id)?, limited(label, *levels, *added))
            }
            EventGain::Learned(id, true) => format!("习得{}", skill_name(*id)?),
            EventGain::Learned(id, false) => format!("{}〔已习得或已有上位〕", skill_name(*id)?),
            EventGain::StatusPt(values) => {
                for (name, delta) in ["速", "耐", "力", "根", "智", "技能Pt"].into_iter().zip(values) {
                    if *delta != 0 {
                        parts.push(format!("{name}{delta:+}"));
                    }
                }
                continue;
            }
            EventGain::Vital(amount, actual) => limited("体力", *amount, *actual),
            EventGain::Motivation(amount, actual) => limited("干劲", *amount, *actual),
            EventGain::Friendship(amount, actual) => limited("牵绊", *amount, *actual),
            EventGain::MaxVital(amount, actual) => limited("体力上限", *amount, *actual),
            EventGain::Development(delta) => format!("发展Pt{delta:+}"),
            EventGain::Extra(extra) => extra.to_string(),
            EventGain::Added(flags) => condition_names(flags),
            EventGain::Protected(flags) => format!("幸运体质抵消{}", condition_names(flags)),
            EventGain::Removed(flags) => format!("治疗{}", condition_names(flags)),
            EventGain::Unlock => "解锁外出".to_owned(),
            EventGain::TuckerUnlock(true) => "回复体力、技能Pt、解锁外出".to_owned(),
            EventGain::TuckerUnlock(false) => "速耐根、直线回复、解锁外出".to_owned(),
            EventGain::TuckerThird(Some(vital)) => format!("体力{vital:+}"),
            EventGain::TuckerThird(None) => "五维、技能Pt".to_owned(),
            EventGain::TuckerBonus(development, pt) => format!("发展Pt{development:+} 技能Pt{pt:+}"),
        };
        parts.push(text);
    }
    if parts.is_empty() {
        parts.push("无净增益".into());
    }
    Ok(parts.join(" "))
}

pub(super) fn render(effects: &[Vec<EventOutcome>]) -> Result<Vec<String>> {
    effects
        .iter()
        .map(|rows| Ok(rows.iter().map(describe).collect::<Result<Vec<_>>>()?.join(" / ")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_conditions_and_repeated_rewards_are_named() -> Result<()> {
        let flags = UmaFlags {
            qiezhe: true,
            aijiao: true,
            good_trainer: true,
            positive_thinking_count: 2,
            lucky_count: 1,
            refresh_mind: 2,
            ..Default::default()
        };
        let illnesses = UmaFlags {
            ill: Ill::ALL_KINDS,
            bad_trainer: true,
            ..Default::default()
        };
        let labels = render(&[
            vec![vec![EventGain::Added(flags)]],
            vec![
                vec![EventGain::Added(illnesses.clone())],
                vec![EventGain::Removed(illnesses)],
            ],
        ])?;
        assert_eq!(labels[0], "切者、爱娇、练习上手○、正向思考×2、幸运体质、休息的心得×2");
        let names = "熬夜、懒惰成性、皮肤粗糙、变胖、偏头痛、练习下手";
        assert_eq!(labels[1], format!("{names} / 治疗{names}"));
        Ok(())
    }

    #[test]
    fn tip_names_and_limited_gains_use_real_increments() -> Result<()> {
        Data::init(island_core::testing::data_dir().canonicalize()?)?;
        let tip = |id, rarity, levels, added| EventGain::Tip { id, rarity, levels, added };
        let labels = render(&[
            vec![vec![tip(200382, 1, 3, 1), tip(200382, 1, 1, 0), tip(200381, 2, 2, 2)]],
            vec![vec![EventGain::Vital(20, 2), EventGain::Friendship(7, 0)], vec![]],
        ])?;
        assert_eq!(
            labels[0],
            "直线回复 灵感+3〔实+1〕 直线回复 灵感+1〔已满〕 好转一息 金技能灵感+2"
        );
        assert_eq!(labels[1], "体力+20〔实+2〕 牵绊+7〔已满〕 / 无净增益");
        Ok(())
    }

    #[test]
    fn acupuncture_shows_protection_direct_skills_and_the_actual_cap() -> Result<()> {
        Data::init(island_core::testing::data_dir().canonicalize()?)?;
        let blocked = UmaFlags {
            bad_trainer: true,
            ill: Ill::BAD_TRAINER,
            ..Default::default()
        };
        let labels = render(&[
            vec![vec![
                EventGain::Learned(200352, true),
                EventGain::Learned(200382, false),
            ]],
            vec![
                vec![EventGain::Vital(40, 40), EventGain::MaxVital(12, 8)],
                vec![EventGain::Protected(blocked)],
            ],
        ])?;
        assert_eq!(labels[0], "习得弯道回复○ 直线回复〔已习得或已有上位〕");
        assert_eq!(labels[1], "体力+40 体力上限+12〔实+8〕 / 幸运体质抵消练习下手");
        Ok(())
    }
}

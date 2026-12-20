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

fn describe(outcome: &EventOutcome) -> Result<String> {
    let mut parts = Vec::new();
    for gain in outcome {
        let text = match gain {
            EventGain::Tip(id, amount, actual) => {
                let id = id.to_string();
                let name = Data::get()?
                    .text
                    .get("47")
                    .and_then(|names| names.get(&id))
                    .unwrap_or(&id);
                format!("{name} {}", limited("灵感", *amount, *actual))
            }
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
            EventGain::MaxVital(delta) => format!("上限{delta:+}"),
            EventGain::Development(delta) => format!("发展Pt{delta:+}"),
            EventGain::Extra(extra) => extra.to_string(),
            EventGain::Added(flags) => condition_names(flags),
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
        let labels = render(&[
            vec![vec![
                EventGain::Tip(200382, 3, 1),
                EventGain::Tip(200382, 1, 0),
                EventGain::Tip(200381, 2, 2),
            ]],
            vec![vec![EventGain::Vital(20, 2), EventGain::Friendship(7, 0)], vec![]],
        ])?;
        assert_eq!(
            labels[0],
            "直线回复 灵感+3〔实+1〕 直线回复 灵感+1〔已满〕 好转一息 灵感+2"
        );
        assert_eq!(labels[1], "体力+20〔实+2〕 牵绊+7〔已满〕 / 无净增益");
        Ok(())
    }
}

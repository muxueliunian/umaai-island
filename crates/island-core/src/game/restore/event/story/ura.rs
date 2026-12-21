//! URA 原文只作交叉检查，不从描述补造数值。灵感与台服预览共用技能账本。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail, ensure};
use umaai::protocol::StoryEffectValue;
use umaai_core::Data;
use umasim::game::Game;

use super::{EventInput, Gain, IslandGame};

fn skill_id(name: &str) -> Result<u32> {
    static SKILLS: LazyLock<serde_json::Result<BTreeMap<String, u32>>> =
        LazyLock::new(|| serde_json::from_str(include_str!("../../../../../../../data/ura_skills.json")));
    let skills = SKILLS.as_ref().map_err(|e| anyhow!("URA 技能表读取失败：{e}"))?;
    let key = name.trim().replace(['◯', '〇'], "○");
    skills
        .get(&key)
        .copied()
        .with_context(|| format!("URA 灵感「{name}」无法唯一对应台服技能，等待台服预览"))
}

// 逐项核对明确的有符号增量。全角数字也能暴露结构化数值中的缺项。
fn check_text(text: &str, effect: &StoryEffectValue, skills: &[u32]) -> Result<()> {
    let normalized: String = text
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '＋' => '+',
            '－' | '−' => '-',
            _ => c,
        })
        .collect();
    let mut tips = Vec::new();
    for clause in normalized.split(['、', ',', '，', ';', '；', '\n']) {
        let Some(sign) = clause.rfind(['+', '-']) else {
            continue;
        };
        let (field, signed) = clause.split_at(sign);
        let field = field.trim();
        let slot = match field {
            "速度" | "スピード" => 0..1,
            "耐力" | "スタミナ" => 1..2,
            "力量" | "パワー" => 2..3,
            "根性" => 3..4,
            "智力" | "賢さ" => 4..5,
            "全属性" | "全屬性" | "全ステータス" => 0..5,
            "技能Pt" | "技能 Pt" | "スキルPt" => 5..6,
            "体力" | "體力" => 7..8,
            "干劲" | "幹勁" | "やる気" => 9..10,
            // 十槽表会遗漏体力上限，也可能把随机或上次训练的增量平均摊到五维。
            "体力の最大値" | "体力上限" | "體力上限" | "之前训练的属性" | "直前のトレーニング能力" =>
            {
                bail!("URA 数值槽无法表达{field}，等待台服预览")
            }
            _ if (field.starts_with("随机") && field.ends_with("属性"))
                || (field.starts_with("ランダム") && field.ends_with("ステータス")) =>
            {
                bail!("URA 随机属性缺少确定落点，等待台服预览")
            }
            _ if field.ends_with("羁绊") || field.ends_with("絆ゲージ") => 8..9,
            _ if field.ends_with("Hint Lv") || field.ends_with("ヒントLv") => {
                let (name, _) = field
                    .strip_prefix('「')
                    .and_then(|s| s.split_once('」'))
                    .context("URA 灵感名称不明")?;
                tips.push(skill_id(name)?);
                6..7
            }
            _ => continue,
        };
        let amount: i32 = signed.trim().parse().context("URA 增量不确定，等待台服预览")?;
        ensure!(
            effect.values[slot].iter().all(|&n| n == amount),
            "URA 原文「{}」与结构化数值冲突，等待台服预览",
            clause.trim()
        );
    }
    // 多技能共用一个等级槽，只有原文逐项确认时才能应用到每一组。
    ensure!(
        (tips.is_empty() && skills.len() <= 1) || tips == skills,
        "URA 灵感名称或等级不一致，等待台服预览"
    );
    Ok(())
}

impl EventInput {
    pub(super) fn story_gain(
        &self,
        game: &IslandGame,
        number: u32,
        text: &str,
        effect: &StoryEffectValue,
    ) -> Result<Gain> {
        ensure!(
            effect.extras.is_empty() && effect.buff_name.as_deref().is_none_or(str::is_empty),
            "URA 事件含未核实的特殊效果，等待台服预览"
        );
        ensure!(
            effect.values.len() == 10 && effect.values.iter().all(|v| (-1000..=1000).contains(v)),
            "URA 事件数值槽位无效"
        );
        let mut value = effect.to_action_value()?;
        ensure!(value != Default::default(), "URA 事件仅有占位效果");
        let skills = effect
            .skill_names
            .iter()
            .map(|s| skill_id(s))
            .collect::<Result<Vec<_>>>()?;
        check_text(text, effect, &skills)?;
        let target = if value.friendship == 0 {
            None
        } else if let Some(slot) = game.person_index_of_card(self.support_card_id) {
            Some(slot)
        } else {
            // 台服类别 5 的来宾事件不增加牵绊。必须先核对支援卡所属角色或卡片剧情。
            let card = Data::get()?
                .get_card(self.support_card_id)
                .context("URA 事件牵绊归属不明")?;
            let owner = self.story_id.checked_sub(800_000_000).context("URA 事件牵绊归属不明")? / 1000;
            ensure!(
                value.friendship > 0 && (owner == card.chara_id || owner == self.support_card_id),
                "URA 事件牵绊归属不明"
            );
            value.friendship = 0;
            None
        };
        // 经典年新年第一项的目标属性随角色变化，旧 URA 表仍可能写 +10。
        if self.event_id == 3001 && self.trainee_story(game, 101) && game.day()? == 25 && number == 1 {
            let axes = &mut value.status_pt[..5];
            ensure!(
                axes.iter().filter(|&&n| n != 0).count() == 1 && axes.iter().any(|&n| matches!(n, 10 | 25)),
                "新年抱负的目标属性不明"
            );
            for n in axes {
                if *n == 10 {
                    *n = 25;
                }
            }
        }
        Gain::from_value(value, target, &skills)
    }
}

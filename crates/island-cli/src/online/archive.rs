//! 回放沿用引擎的目录和文件名规则。同一回合先读无后缀首帧，再按序号数值读取。

use std::fs;
use std::path::Path;
use std::vec::IntoIter;

use anyhow::{Context, Result, ensure};
use umaai::protocol::channel::FINAL_SCORE_SUFFIX;
use umaai::protocol::{FrameKind, RawFrame, plugin_dir};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Sequence {
    First,
    // 去掉前导零后先比位数，再比数字串。序号不受整数类型上限约束。
    Number(usize, String),
    Other,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Position {
    Turn(i32, Sequence),
    Final,
}

fn key(name: &str) -> Option<(u64, Position)> {
    let rest = name.strip_prefix("game")?;
    if FrameKind::from_file_name(name) == Some(FrameKind::FinalScore) {
        return Some((rest.strip_suffix(FINAL_SCORE_SUFFIX)?.parse().ok()?, Position::Final));
    }
    let (game, tail) = rest.strip_suffix(".json")?.split_once("_turn")?;
    // ReplaySource 只要求回合号有连续数字前缀，混合后缀的帧也参与回放。
    let (turn, suffix) = tail.split_at(tail.bytes().take_while(u8::is_ascii_digit).count());
    let sequence = if suffix.is_empty() {
        Sequence::First
    } else if let Some(digits) = suffix.strip_prefix('_')
        && !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        let digits = digits.trim_start_matches('0');
        Sequence::Number(digits.len(), digits.to_owned())
    } else {
        Sequence::Other
    };
    Some((game.parse().ok()?, Position::Turn(turn.parse().ok()?, sequence)))
}

pub(super) fn load(dir: &Path) -> Result<IntoIter<RawFrame>> {
    let plugin = plugin_dir(dir);
    let dir = if plugin.is_dir() { &plugin } else { dir };
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("读回放目录失败，{}", dir.display()))? {
        let entry = entry?;
        if let Some(index) = key(&entry.file_name().to_string_lossy()) {
            files.push((index, entry.path()));
        }
    }
    ensure!(
        files.iter().any(|((_, pos), _)| matches!(pos, Position::Turn(..))),
        "回放目录里没有回合帧，{}",
        dir.display()
    );
    // 同序号和混合后缀按原文件名排序。排序键与路径始终成对，避免两次扫描目录时错配原文。
    files.sort();
    let mut frames = Vec::with_capacity(files.len());
    for ((_, position), path) in files {
        let kind = match position {
            Position::Turn(..) => FrameKind::ThisTurn,
            Position::Final => FrameKind::FinalScore,
        };
        let contents = fs::read_to_string(&path).with_context(|| format!("读回放帧失败，{}", path.display()))?;
        frames.push(RawFrame { kind, contents });
    }
    Ok(frames.into_iter())
}

#[cfg(test)]
mod tests {
    use super::super::tests::TestDir;
    use super::super::{Input, Options};
    use super::*;

    #[test]
    fn plugin_subdir_keeps_mixed_suffixes_and_appends_each_final() -> Result<()> {
        let dir = TestDir::new("archive")?;
        let plugin = plugin_dir(&dir.0);
        fs::create_dir_all(&plugin)?;
        fs::write(dir.0.join("game1_turn1.json"), "外层副本")?;
        for skipped in ["thisTurn.json", "game2_turn_bad.json", "game2_turn2147483648.json"] {
            fs::write(plugin.join(skipped), "忽略")?;
        }
        let expected = [
            "game2_turn1.json",
            "game2_turn3.json",
            "game2_turn3_0.json",
            "game2_turn3_1.json",
            "game2_turn3_9.json",
            "game2_turn3_10.json",
            "game2_turn3_10_note.json",
            "game2_turn3_more.json",
            "game2_turn3a.json",
            "game2_turn10.json",
            "game2_finalScore.json",
            "game10_turn0.json",
            "game10_finalScore.json",
        ];
        for name in expected.iter().rev() {
            fs::write(plugin.join(name), name)?;
        }
        let options =
            Options::parse(["--root".to_owned(), dir.0.display().to_string(), "--replay".into()].into_iter())?;
        let (Input::Replay(frames), session) = options.input()? else {
            anyhow::bail!("显式回放不应进入监听");
        };
        assert!(session.live_dir.is_none());
        let frames: Vec<_> = frames.collect();
        assert_eq!(frames.iter().map(|f| f.contents.as_str()).collect::<Vec<_>>(), expected);
        for frame in frames {
            assert_eq!(
                frame.kind == FrameKind::FinalScore,
                frame.contents.ends_with(FINAL_SCORE_SUFFIX)
            );
        }
        Ok(())
    }

    #[test]
    fn leading_zeroes_sort_numerically_even_without_large_sequence_numbers() -> Result<()> {
        let dir = TestDir::new("sequence")?;
        fs::write(dir.0.join("game1_finalScore.json"), "终局")?;
        assert!(load(&dir.0).is_err());
        for suffix in ["_1", "_0", "_0003", "_2", "_02", ""] {
            fs::write(dir.0.join(format!("game1_turn4{suffix}.json")), suffix)?;
        }
        let frames: Vec<_> = load(&dir.0)?.map(|frame| frame.contents).collect();
        assert_eq!(frames, ["", "_0", "_1", "_02", "_2", "_0003", "终局"]);
        Ok(())
    }
}

//! URA 与离线局包共用决策路径。只记录当前局身份，不跨帧推演游戏。

mod board;
mod display;

use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use island_ai::SCENARIO_KEY;
use island_core::SCENARIO_ID;
use serde::Deserialize;
use serde_json::{Value, json};
use umaai::protocol::channel::{FINAL_SCORE_SUFFIX, FRAME_THIS_TURN, PORTABLE_DIR};
use umaai::protocol::{FinalScoreFrame, FrameKind, FrameSource, RawFrame, error_payload, final_payload, plugin_dir};

use crate::bridge::{Engine, Failure, FrameOutput};

#[derive(Default)]
struct Options {
    root: PathBuf,
    data: Option<PathBuf>,
    seed: Option<u64>,
    search_n: Option<usize>,
    json: Option<bool>,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = Self {
            root: PathBuf::from("."),
            ..Self::default()
        };
        while let Some(key) = args.next() {
            let mut value = || args.next().with_context(|| format!("{key} 缺少值"));
            match key.as_str() {
                "--root" => options.root = value()?.into(),
                "--data-root" => options.data = Some(value()?.into()),
                "--seed" => options.seed = Some(value()?.parse().context("--seed 必须是 u64")?),
                "--search-n" => options.search_n = Some(value()?.parse().context("--search-n 必须是非负整数")?),
                "--json" | "--text" => {
                    let json = key == "--json";
                    ensure!(options.json.is_none_or(|v| v == json), "--json 与 --text 互斥");
                    options.json = Some(json);
                }
                _ => bail!("online 未知参数 {key}"),
            }
        }
        Ok(options)
    }

    fn data_root(&self) -> Result<PathBuf> {
        if let Some(path) = &self.data {
            return Ok(path.clone());
        }
        let exe = std::env::current_exe()?;
        let dir = exe.parent().context("缺少程序目录")?;
        [
            self.root.join("island-data"),
            dir.join("../island-data"),
            PathBuf::from("data"),
            dir.join("../../data"),
        ]
        .into_iter()
        .find(|p| p.join("island.json").is_file())
        .context("找不到无人岛数据，请指定 --data-root")
    }

    fn engine(&self) -> Result<Engine> {
        let data = self.data_root()?;
        Engine::online(&data, self.seed, self.search_n)
            .with_context(|| format!("加载无人岛数据失败，{}", data.display()))
    }

    fn input(&self) -> Result<(FrameSource, Session)> {
        if !self.root.join(PORTABLE_DIR).is_dir() {
            return Ok((FrameSource::open_replay(&self.root)?, Session::default()));
        }
        let dir = plugin_dir(&self.root);
        fs::create_dir_all(&dir).with_context(|| format!("无法创建插件目录 {}", dir.display()))?;
        let session = Session {
            live_dir: Some(dir),
            active: None,
        };
        Ok((FrameSource::open_live(&self.root)?, session))
    }

    fn output<'a>(&self, out: &'a mut (impl Write + IsTerminal), live: bool) -> Result<display::Display<'a>> {
        let json = self.json.unwrap_or_else(|| !out.is_terminal());
        display::Display::start(out, json, live)
    }
}

// 真机超时只代表本次没有新帧，回放的空帧表示文件已读完。
fn poll_frame<T>(live: bool, mut read: impl FnMut() -> Result<Option<T>>) -> Result<Option<T>> {
    loop {
        let frame = read()?;
        if frame.is_some() || !live {
            return Ok(frame);
        }
    }
}

#[derive(Default)]
struct Session {
    active: Option<(u64, u64)>,
    live_dir: Option<PathBuf>,
}

// 正常结束后插件保留 thisTurn。重启时不能拿已结束的最后一帧再给一次建议。
// 只比较同一局两个文件的时间，不以局号大小区分不同服务器或账号。
fn finished(dir: &Path, id: u64) -> Result<bool> {
    let path = dir.join(format!("game{id}{FINAL_SCORE_SUFFIX}"));
    if !path.try_exists()? {
        return Ok(false);
    }
    Ok(path.metadata()?.modified()? >= dir.join(FRAME_THIS_TURN).metadata()?.modified()?)
}

impl Session {
    fn accept(
        &mut self,
        raw: &RawFrame,
        value: &Value,
        engine: &Engine,
        display: &mut display::Display<'_>,
    ) -> Result<Option<FrameOutput>, Failure> {
        if raw.kind == FrameKind::FinalScore {
            let Some((game_id, uma_id)) = self.active else {
                return Ok(None);
            };
            if value["scenarioId"] != SCENARIO_ID || value["single_mode_chara_id"] != game_id {
                return Ok(None);
            }
            if let Some(dir) = &self.live_dir
                && !finished(dir, game_id)?
            {
                return Ok(None);
            }
            let last = FinalScoreFrame::deserialize(value)?;
            if u64::from(last.uma_id) != uma_id {
                return Ok(None);
            }
            if !last.is_usable() || !matches!(last.state, 2 | 3) {
                return Err(Failure::invalid("终局数据不完整或状态不正确"));
            }
            self.active = None;
            let mut result = final_payload(last.turn, SCENARIO_KEY, true, None, None, None);
            result["single_mode_chara_id"] = json!(game_id);
            result["skill_pt"] = json!(last.skill_pt);
            return Ok(Some(result.into()));
        }

        let base = &value["baseGame"];
        self.active = None;
        let scenario = base["scenarioId"]
            .as_u64()
            .ok_or_else(|| Failure::invalid("缺少剧本编号"))?;
        if scenario != u64::from(SCENARIO_ID) {
            return Ok(None);
        }
        let game_id = base["single_mode_chara_id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| Failure::invalid("缺少育成局号"))?;
        let uma_id = base["umaId"].as_u64().ok_or_else(|| Failure::invalid("缺少衣装编号"))?;
        if let Some(dir) = &self.live_dir
            && finished(dir, game_id)?
        {
            return Ok(None);
        }
        self.active = Some((game_id, uma_id));
        let decision = engine.plugin_decision(value, game_id, |game, input, actions| {
            display.board(game_id, game, input, actions)
        })?;
        if let Some(dir) = &self.live_dir
            && (finished(dir, game_id)?
                || fs::read(dir.join(FRAME_THIS_TURN)).context("复核当前帧失败")? != raw.contents.as_bytes())
        {
            // 搜索期间已切换到下一帧。后续通知会触发对该帧的决策。
            return Ok(None);
        }
        Ok(Some(decision))
    }

    fn process(&mut self, raw: &RawFrame, engine: &Engine, display: &mut display::Display<'_>) -> Option<FrameOutput> {
        let value = match serde_json::from_str(&raw.contents) {
            Ok(value) => value,
            Err(e) => return Some(error_payload(SCENARIO_KEY, &format!("无法解析小黑板帧，{e}")).into()),
        };
        match self.accept(raw, &value, engine, display) {
            Ok(result) => result,
            Err(error) => {
                let base = value.get("baseGame").unwrap_or(&value);
                let mut result = error_payload(SCENARIO_KEY, &error.message);
                result["single_mode_chara_id"] = base["single_mode_chara_id"].clone();
                result["turn"] = base["turn"].clone();
                result["decision_kind"] = value["pioneer"]["stage"].clone();
                result["error"] = json!(error);
                Some(result.into())
            }
        }
    }
}

/// 监听 URA 便携目录，或回放直接包含回合帧的目录。实机单帧错误不会停止监听。
pub fn run_online(args: impl Iterator<Item = String>) -> Result<()> {
    let args = args.collect::<Vec<_>>();
    if args.iter().any(|s| matches!(s.as_str(), "--help" | "-h")) {
        println!("island online [--root 目录] [--data-root 数据目录] [--seed N] [--search-n 0..4096] [--json|--text]");
        println!("含 .portable 的 URA 根目录使用实时监听。解压的局包目录逐帧回放。");
        println!("搜索预算默认读取 island_config.toml，设为 0 使用基策。终端显示中文，重定向输出 JSON 行。");
        return Ok(());
    }
    let opts = Options::parse(args.into_iter())?;
    let engine = opts.engine()?;
    let (mut source, mut session) = opts.input()?;
    let live = !source.is_replay();
    let mut out = io::stdout().lock();
    let mut display = opts.output(&mut out, live)?;
    let mut errors = 0;
    let mut decisions = 0;
    let mut finals = 0;
    while let Some(frame) = poll_frame(live, || {
        let frame = source.next_frame(Duration::from_millis(250))?;
        for note in source.drain_notes() {
            eprintln!("小黑板读取提示 {note:?}");
        }
        Ok(frame)
    })? {
        let Some(output) = session.process(&frame, &engine, &mut display) else {
            display.clear_progress()?;
            continue;
        };
        match output.payload["type"].as_str() {
            Some("error") => errors += 1,
            Some("decision") => decisions += 1,
            Some("final") => finals += 1,
            _ => {}
        }
        display.write(&output)?;
    }
    display.summary(decisions, finals, errors)?;
    ensure!(errors == 0, "回放中有 {errors} 帧失败");
    ensure!(decisions > 0, "回放中没有无人岛决策帧");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_sources_retry_empty_polls() -> Result<()> {
        for live in [true, false] {
            let mut frames = [None, Some(7)].into_iter();
            let frame = poll_frame(live, || frames.next().context("读取次数超出预期"))?;
            assert_eq!(frame, live.then_some(7));
        }
        Ok(())
    }
}

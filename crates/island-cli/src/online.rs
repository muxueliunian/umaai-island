//! URA 与离线局包共用决策路径。按局记录运气与实选，不跨帧推演游戏。

mod archive;
mod board;
mod display;

use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail, ensure};
use island_ai::SCENARIO_KEY;
use island_core::SCENARIO_ID;
use serde::Deserialize;
use serde_json::{Value, json};
use umaai::protocol::channel::{FINAL_SCORE_SUFFIX, FRAME_THIS_TURN, PORTABLE_DIR};
use umaai::protocol::{FinalScoreFrame, FrameKind, FrameSource, RawFrame, error_payload, final_payload, plugin_dir};

use crate::bridge::{Engine, Failure, FrameOutput, Preview, RecentDecision};
use crate::luck;

#[derive(Default)]
struct Options {
    root: PathBuf,
    data: Option<PathBuf>,
    seed: Option<u64>,
    search_n: Option<usize>,
    json: Option<bool>,
    replay: bool,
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
                "--replay" => options.replay = true,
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

    fn input(&self) -> Result<(Input, Session)> {
        if self.replay || !self.root.join(PORTABLE_DIR).is_dir() {
            return Ok((Input::Replay(archive::load(&self.root)?), Session::new(None)?));
        }
        let dir = plugin_dir(&self.root);
        fs::create_dir_all(&dir).with_context(|| format!("无法创建插件目录 {}", dir.display()))?;
        let session = Session::new(Some(dir))?;
        Ok((Input::Live(FrameSource::open_live(&self.root)?), session))
    }

    fn output<'a>(&self, out: &'a mut (impl Write + IsTerminal), live: bool) -> Result<display::Display<'a>> {
        let json = self.json.unwrap_or_else(|| !out.is_terminal());
        display::Display::start(out, json, live)
    }
}

enum Input {
    Live(FrameSource),
    Replay(std::vec::IntoIter<RawFrame>),
}

impl Input {
    fn next(&mut self) -> Result<Option<RawFrame>> {
        poll_frame(matches!(self, Self::Live(_)), || match self {
            Self::Replay(frames) => Ok(frames.next()),
            Self::Live(source) => {
                let frame = source.next_frame(Duration::from_millis(250))?;
                for note in source.drain_notes() {
                    eprintln!("小黑板读取提示 {note:?}");
                }
                Ok(frame)
            }
        })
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

struct Session {
    active: Option<(u64, u64)>,
    live_dir: Option<PathBuf>,
    last_turn: Option<u64>,
    last_contents: Option<String>,
    recent: RecentDecision,
    luck: luck::Session,
}

fn modified(path: &Path) -> io::Result<Option<SystemTime>> {
    match path.metadata().and_then(|meta| meta.modified()) {
        Ok(stamp) => Ok(Some(stamp)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

// 同局终局帧应晚于当前回合帧。插件已经移除 thisTurn 时，仍可接收已匹配局号的终局帧。
fn finished(dir: &Path, id: u64, turn: Option<SystemTime>) -> Result<bool> {
    let Some(score) = modified(&dir.join(format!("game{id}{FINAL_SCORE_SUFFIX}")))? else {
        return Ok(false);
    };
    let turn = match turn {
        Some(stamp) => Some(stamp),
        None => modified(&dir.join(FRAME_THIS_TURN))?,
    };
    Ok(turn.is_none_or(|stamp| score >= stamp))
}

// 提交事件后到下一个稳定决策点之间，thisTurn 仍需保留给插件恢复历史。
// 仅拒绝同局、同事件、同一份文件的提交记录。旧版本或损坏的旁路文件不参与判断。
#[derive(Deserialize)]
struct Submission {
    schema: u8,
    single_mode_chara_id: u64,
    turn: u8,
    event_id: u32,
    story_id: u32,
    frame_mtime_ns: u64,
}

impl Submission {
    fn seen(&self, frame: &Value, modified: SystemTime) -> bool {
        let base = &frame["baseGame"];
        let event = &frame["pioneer"]["event"];
        self.schema == 1
            && base["single_mode_chara_id"] == self.single_mode_chara_id
            && base["turn"] == self.turn
            && event["event_id"] == self.event_id
            && event["story_id"] == self.story_id
            && modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .is_ok_and(|time| time.as_nanos() == u128::from(self.frame_mtime_ns))
    }

    // 标记缺失是常态。短暂的共享锁或未写完的 JSON 允许再读两次。
    fn read(mut read: impl FnMut() -> io::Result<Vec<u8>>) -> Option<Self> {
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            match read() {
                Ok(bytes) => {
                    if let Ok(marker) = serde_json::from_slice(&bytes) {
                        return Some(marker);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
                Err(_) => {}
            }
        }
        None
    }
}

// 插件写盘瞬间的 Windows 共享冲突或读期间文件变动允许短重试，避免误报失败。
fn read_turn_snapshot(
    mut read: impl FnMut() -> io::Result<Option<(SystemTime, Vec<u8>)>>,
) -> io::Result<Option<(SystemTime, Vec<u8>)>> {
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        match read() {
            Ok(snapshot) => return Ok(snapshot),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) if attempt < 2 && matches!(e.raw_os_error(), Some(32 | 33)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

fn open_turn_snapshot(path: &Path, expected_len: usize) -> io::Result<Option<(SystemTime, Vec<u8>)>> {
    let mut file = fs::File::open(path)?;
    let stamp = file.metadata()?.modified()?;
    let mut bytes = Vec::with_capacity(expected_len);
    file.read_to_end(&mut bytes)?;
    if file.metadata()?.modified()? != stamp {
        return Ok(None);
    }
    Ok(Some((stamp, bytes)))
}

impl Session {
    fn new(live_dir: Option<PathBuf>) -> Result<Self> {
        Ok(Self {
            active: None,
            live_dir,
            last_turn: None,
            last_contents: None,
            recent: RecentDecision::default(),
            luck: luck::Session::new()?,
        })
    }

    #[cfg(test)]
    fn search_count(&self) -> usize {
        self.recent.search_count()
    }

    fn interrupt_luck(&mut self) {
        self.luck.interrupt();
        self.last_contents = None;
    }

    // 同决策点已出现内容变化却被更新帧顶掉时，旧快照不再代表实选前局面。
    // 重复通知、新回合开局买技能或秒点强制赛交由 follows 核实，不误断运气。
    fn on_stale(&mut self, engine: &Engine, game_id: u64, uma_id: u64, value: &Value, raw: &RawFrame) {
        if self.active != Some((game_id, uma_id)) {
            return;
        }
        let Some(turn) = value["baseGame"]["turn"].as_u64().and_then(|t| i32::try_from(t).ok()) else {
            return;
        };
        let plan = match value["pioneer"]["stage"].as_str() {
            Some("train") => false,
            Some("plan") => true,
            _ => return,
        };
        if self.luck.is_pending_at(turn, plan)
            && self.last_contents.as_deref() != Some(raw.contents.as_str())
            && !engine.repeats_board(&self.recent, game_id, value)
        {
            self.recent.discard_published();
            self.interrupt_luck();
        }
    }

    // 文件通知可能已排队。搜索前后各检查一次，过时的帧不显示建议也不推进运气。
    fn current(&self, raw: &RawFrame, id: u64, value: &Value) -> Result<bool> {
        let Some(dir) = &self.live_dir else {
            return Ok(true);
        };
        let path = dir.join(FRAME_THIS_TURN);
        let Some((stamp, bytes)) =
            read_turn_snapshot(|| open_turn_snapshot(&path, raw.contents.len())).context("复核当前帧失败")?
        else {
            return Ok(false);
        };
        if bytes != raw.contents.as_bytes() || finished(dir, id, Some(stamp))? {
            return Ok(false);
        }
        if value["pioneer"]["stage"] == "event" {
            let marker = dir.join("pioneer_event_submitted.json");
            if Submission::read(|| fs::read(&marker)).is_some_and(|submission| submission.seen(value, stamp)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn accept(
        &mut self,
        raw: &RawFrame,
        value: &Value,
        engine: &Engine,
        mut ready: impl FnMut(u64, Preview<'_>) -> Result<()>,
    ) -> Result<Option<FrameOutput>, Failure> {
        if raw.kind == FrameKind::FinalScore {
            let Some((game_id, uma_id)) = self.active else {
                return Ok(None);
            };
            if value["scenarioId"] != SCENARIO_ID || value["single_mode_chara_id"] != game_id {
                return Ok(None);
            }
            if let Some(dir) = &self.live_dir
                && !finished(dir, game_id, None)?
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
            self.last_contents = None;
            self.recent.clear();
            let mut result = final_payload(last.turn, SCENARIO_KEY, true, None, None, None);
            result["single_mode_chara_id"] = json!(game_id);
            result["skill_pt"] = json!(last.skill_pt);
            return Ok(Some(result.into()));
        }

        let base = &value["baseGame"];
        let scenario = base["scenarioId"]
            .as_u64()
            .ok_or_else(|| Failure::invalid("缺少剧本编号"))?;
        if scenario != u64::from(SCENARIO_ID) {
            self.active = None;
            self.recent.clear();
            self.interrupt_luck();
            return Ok(None);
        }
        let game_id = base["single_mode_chara_id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or_else(|| Failure::invalid("缺少育成局号"))?;
        let uma_id = base["umaId"].as_u64().ok_or_else(|| Failure::invalid("缺少衣装编号"))?;
        if !self.current(raw, game_id, value)? {
            self.on_stale(engine, game_id, uma_id, value, raw);
            return Ok(None);
        }
        let turn = base["turn"].as_u64().ok_or_else(|| Failure::invalid("缺少育成回合"))?;
        let result = engine.plugin_decision(value, game_id, &mut self.recent, |preview| ready(game_id, preview));
        if !matches!(&result, Ok((frame, _)) if frame.payload["type"] == "decision") {
            self.recent.clear();
        }
        if !self.current(raw, game_id, value)? {
            self.on_stale(engine, game_id, uma_id, value, raw);
            return Ok(None);
        }
        let (mut decision, observation) = result?;
        let restart = self.active != Some((game_id, uma_id)) || self.last_turn.is_some_and(|prev| turn < prev);
        let fresh = restart.then(luck::Session::new).transpose()?;
        let previous = fresh.as_ref().unwrap_or(&self.luck);
        let observed = observation.is_some();
        let updated = if let Some(obs) = observation {
            let next = match engine.review(previous, obs, &value["pioneer"], &mut decision) {
                Ok(next) => next,
                Err(err) => {
                    self.recent.clear();
                    let notes = decision.payload["scenario_extra"]["diagnostics"]["warnings"]
                        .as_array_mut()
                        .context("缺少诊断信息")?;
                    notes.push(json!(format!("运气复评中断，下次重新起算（{err:#}）")));
                    Some(luck::Session::new()?)
                }
            };
            if !self.current(raw, game_id, value)? {
                self.on_stale(engine, game_id, uma_id, value, raw);
                return Ok(None);
            }
            next
        } else {
            None
        };
        if let Some(next) = updated.or(fresh) {
            self.luck = next;
        }
        // 复用已展示的面板也必须处理同日的阶段回退。
        if decision.payload["scenario_extra"]["decision_source"] == "forced_single" {
            let action = &decision.payload["scenario_extra"]["action"];
            let target = match action["race_kind"].as_str() {
                Some("target" | "final") => Some(u32::deserialize(&action["program_id"])?),
                _ => None,
            };
            self.luck.forced(
                i32::try_from(turn).context("回合越界")?,
                decision.payload["decision_kind"] == "plan",
                target,
            );
        }
        if observed {
            self.last_contents = Some(raw.contents.clone());
        } else if restart {
            self.last_contents = None;
        }
        self.active = Some((game_id, uma_id));
        self.last_turn = Some(turn);
        self.recent.confirm(&mut decision);
        Ok(Some(decision))
    }

    fn process(&mut self, raw: &RawFrame, engine: &Engine, display: &mut display::Display<'_>) -> Option<FrameOutput> {
        let value = match serde_json::from_str(&raw.contents) {
            Ok(value) => value,
            Err(e) => {
                if raw.kind == FrameKind::ThisTurn {
                    self.recent.clear();
                    self.interrupt_luck();
                }
                return Some(error_payload(SCENARIO_KEY, &format!("无法解析小黑板帧，{e}")).into());
            }
        };
        let mut forced = false;
        let result = self.accept(raw, &value, engine, |id, preview| {
            forced = preview.forced();
            display.preview(id, preview)
        });
        match result {
            Ok(result) => result,
            Err(error) => {
                if raw.kind == FrameKind::ThisTurn {
                    self.recent.clear();
                    if !forced && value["pioneer"]["stage"] != "event" {
                        self.interrupt_luck();
                    }
                }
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

/// 监听 URA 便携目录，或回放局包。显式回放支持便携目录中的插件子目录。
pub fn run_online(args: impl Iterator<Item = String>) -> Result<()> {
    let args = args.collect::<Vec<_>>();
    if args.iter().any(|s| matches!(s.as_str(), "--help" | "-h")) {
        println!(
            "island online [--root 目录] [--replay] [--data-root 数据目录] [--seed N] [--search-n 0..4096] [--json|--text]"
        );
        println!("含 .portable 的 URA 根目录默认实时监听，--replay 回放其插件子目录。普通局包目录直接回放。");
        println!("搜索预算默认读取 island_config.toml，设为 0 使用基策。终端显示中文，重定向输出 JSON 行。");
        return Ok(());
    }
    let opts = Options::parse(args.into_iter())?;
    let engine = opts.engine()?;
    let (mut source, mut session) = opts.input()?;
    let live = matches!(source, Input::Live(_));
    let mut out = io::stdout().lock();
    let mut display = opts.output(&mut out, live)?;
    let mut errors = 0;
    let mut skipped = 0;
    let mut decisions = 0;
    let mut finals = 0;
    while let Some(frame) = source.next()? {
        let Some(output) = session.process(&frame, &engine, &mut display) else {
            display.clear_progress()?;
            continue;
        };
        match output.payload["type"].as_str() {
            Some("error") => errors += 1,
            Some("decision") => decisions += 1,
            Some("info") if output.payload["event"] == "frame_skipped" => skipped += 1,
            Some("final") => finals += 1,
            _ => {}
        }
        display.write(&output)?;
    }
    display.summary(decisions, finals, errors, skipped)?;
    ensure!(errors == 0, "回放中有 {errors} 帧失败");
    ensure!(decisions + skipped > 0, "回放中没有无人岛决策帧");
    Ok(())
}

#[cfg(test)]
mod tests {
    mod reuse;

    use super::*;

    pub(super) struct TestDir(pub(super) PathBuf);

    impl TestDir {
        pub(super) fn new(name: &str) -> io::Result<Self> {
            let path = std::env::temp_dir().join(format!("island-online-{name}-{}", std::process::id()));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn submission(time: u64) -> Vec<u8> {
        json!({
            "schema": 1, "single_mode_chara_id": 7, "turn": 1,
            "event_id": 11, "story_id": 22, "frame_mtime_ns": time
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn event_marker_retries_a_sharing_violation_and_partial_json() {
        let mut reads = [
            Err(io::Error::from_raw_os_error(32)),
            Ok(b"{".to_vec()),
            Ok(submission(42)),
        ]
        .into_iter();
        let marker = Submission::read(|| reads.next().expect("重试次数越界"));
        assert_eq!(marker.map(|m| m.frame_mtime_ns), Some(42));
    }

    #[test]
    fn turn_snapshot_retries_sharing_violations_and_treats_not_found_as_stale() -> Result<()> {
        let stamp = SystemTime::UNIX_EPOCH + Duration::from_secs(7);
        let mut reads = [
            Err(io::Error::from_raw_os_error(32)),
            Err(io::Error::from_raw_os_error(33)),
            Ok(Some((stamp, b"ok".to_vec()))),
        ]
        .into_iter();
        assert_eq!(
            read_turn_snapshot(|| reads.next().expect("重试次数越界"))?,
            Some((stamp, b"ok".to_vec()))
        );
        assert_eq!(
            read_turn_snapshot(|| Err(io::Error::from(io::ErrorKind::NotFound)))?,
            None
        );
        Ok(())
    }

    #[test]
    fn live_event_requires_matching_bytes_and_submission_time() -> Result<()> {
        let dir = TestDir::new("event")?;
        let session = Session::new(Some(dir.0.clone()))?;
        let frame = json!({
            "baseGame": {"turn": 1, "single_mode_chara_id": 7},
            "pioneer": {"stage": "event", "event": {"event_id": 11, "story_id": 22}}
        });
        let raw = RawFrame {
            kind: FrameKind::ThisTurn,
            contents: frame.to_string(),
        };
        let path = dir.0.join(FRAME_THIS_TURN);
        assert!(!session.current(&raw, 7, &frame)?);
        fs::write(&path, &raw.contents)?;
        assert!(session.current(&raw, 7, &frame)?);
        let stamp = path.metadata()?.modified()?.duration_since(SystemTime::UNIX_EPOCH)?;
        let marker = dir.0.join("pioneer_event_submitted.json");
        let time = u64::try_from(stamp.as_nanos())?;
        fs::write(&marker, submission(time))?;
        assert!(!session.current(&raw, 7, &frame)?);
        fs::write(&marker, submission(time - 1))?;
        assert!(session.current(&raw, 7, &frame)?);
        fs::write(&path, "{}")?;
        assert!(!session.current(&raw, 7, &frame)?);
        Ok(())
    }

    #[test]
    fn final_score_accepts_a_removed_turn_but_not_a_newer_turn() -> Result<()> {
        let dir = TestDir::new("final")?;
        assert!(!finished(&dir.0, 7, None)?);
        let end = dir.0.join(format!("game7{FINAL_SCORE_SUFFIX}"));
        fs::write(&end, "{}")?;
        assert!(finished(&dir.0, 7, None)?);
        assert!(!finished(&dir.0, 8, None)?);
        let stamp = end.metadata()?.modified()?;
        assert!(finished(&dir.0, 7, Some(stamp))?);
        fs::File::create(dir.0.join(FRAME_THIS_TURN))?.set_modified(stamp + Duration::from_secs(60))?;
        assert!(!finished(&dir.0, 7, None)?);
        Ok(())
    }

    #[test]
    fn only_live_sources_retry_empty_polls() -> Result<()> {
        for live in [true, false] {
            let mut frames = [None, Some(7)].into_iter();
            let frame = poll_frame(live, || frames.next().context("读取次数超出预期"))?;
            assert_eq!(frame, live.then_some(7));
        }
        Ok(())
    }

    // T1 行动后的待选事件，插件没有收到奖励预览，URA 也没有对应剧情。
    fn pending_event() -> Value {
        let cards = [302604, 300624, 302634, 300194, 300440, 302574];
        let supports = cards
            .iter()
            .enumerate()
            .map(|(slot, code)| {
                json!({
                    "position": slot + 1, "support_card_id": code / 10,
                    "limit_break_count": code % 10, "exp": 118185
                })
            })
            .collect::<Vec<_>>();
        let bonds = [1, 2, 3, 4, 5, 6, 102, 103]
            .map(|id| json!({"target_id": id, "evaluation": 0, "is_outing": 0, "story_step": 0, "is_appear": 1}));
        let levels = [101, 105, 102, 103, 106].map(|id| json!({"command_id": id, "level": 1}));
        let facilities = [101, 102, 103, 104, 105, 106].map(|id| json!({"facility_id": id, "state_id": id * 100}));
        let mut chara = json!({
            "turn": 1, "playing_state": 5, "scenario_id": SCENARIO_ID, "card_id": 108802,
            "route_id": 88, "route_race_id_array": [],
            "speed": 100, "stamina": 100, "power": 100, "guts": 100, "wiz": 100,
            "max_speed": 1900, "max_stamina": 1700, "max_power": 1700, "max_guts": 1600, "max_wiz": 1300,
            "vital": 100, "max_vital": 100, "motivation": 3, "fans": 1, "skill_point": 120,
            "skill_array": [], "skill_tips_array": [], "chara_effect_id_array": [],
            "training_level_info_array": levels, "support_card_array": supports, "evaluation_info_array": bonds
        });
        for (category, values) in [
            ("ground", &["turf", "dirt"][..]),
            ("distance", &["short", "mile", "middle", "long"][..]),
            ("running_style", &["nige", "senko", "sashi", "oikomi"][..]),
        ] {
            for key in values {
                chara[format!("proper_{category}_{key}")] = json!(7);
            }
        }
        let effect = json!({"shared": [0, 0, 0, 0, 0, 0], "event": 0});
        json!({
            "baseGame": {
                "scenarioId": SCENARIO_ID, "single_mode_chara_id": 7, "umaId": 108802, "turn": 0,
                "cardId": cards, "skillScore": 0, "source": "event", "storyId": 2, "isAfterTraining": true
            },
            "pioneer": {
                "version": 1, "stage": "event", "chara_info": chara, "race_condition_array": [],
                "event": {
                    "event_id": 1, "story_id": 2, "choice_numbers": [1, 2], "support_card_id": 0,
                    "play_timing": 6, "remaining_events": 0
                },
                "home_info": {"disable_command_id_array": [], "disable_command_info_array": [], "command_info_array": []},
                "pioneer_data_set": {
                    "pioneer_info": {"pioneer_pt": 0, "planning_cost": 400, "gain_shima_training_pt_array": [200, 400]},
                    "facility_info_array": facilities, "planning_info_array": [], "check_point_info_array": [],
                    "command_info_array": [], "evaluation_info_array": [], "pioneer_point_gain_info_array": [],
                    "shima_training_info": {"remain_num": 0, "shima_training_partner_info_array": []}
                },
                "history": {
                    "complete": true, "train_click_counts": [0, 0, 0, 0, 0], "skill_pt_spent": 0, "tickets": 0,
                    "race_history": [], "events_seen": [], "trains": [], "active": effect, "next": effect
                }
            }
        })
    }

    #[test]
    fn event_replay_distinguishes_missing_rewards_from_a_conflicting_frame() -> Result<()> {
        let engine = Engine::online(&island_core::testing::data_dir(), Some(7), Some(0))?;
        let mut session = Session::new(None)?;
        let mut output = Vec::new();
        let mut display = display::Display::start(&mut output, true, false)?;
        let mut frame = pending_event();
        for vital in [100, -1] {
            frame["pioneer"]["chara_info"]["vital"] = json!(vital);
            let raw = RawFrame {
                kind: FrameKind::ThisTurn,
                contents: frame.to_string(),
            };
            let result = session
                .process(&raw, &engine, &mut display)
                .context("未输出事件处理结果")?;
            display.write(&result)?;
        }
        let lines = std::str::from_utf8(&output)?
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<serde_json::Result<Vec<_>>>()?;
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["event"], "connected");
        let skip = &lines[1];
        assert_eq!(skip["type"], "info", "{skip}");
        assert_eq!(skip["event"], "frame_skipped");
        assert_eq!(skip["after_action"], true);
        assert_eq!(skip["has_preview"], false);
        assert_eq!(skip["choice_numbers"], json!([1, 2]));
        let error = &lines[2];
        assert_eq!(error["type"], "error", "{error}");
        assert_eq!(error["decision_kind"], "event");
        assert_eq!(error["error"]["kind"], "constraint_conflict");
        assert_eq!(error["single_mode_chara_id"], 7);
        assert_eq!(error["turn"], 0);
        Ok(())
    }

    #[test]
    fn failed_or_mutated_same_turn_frames_interrupt_luck_without_breaking_benign_stale_frames() -> Result<()> {
        let dir = island_core::testing::data_dir();
        let engine = Engine::online(&dir, Some(42), Some(2))?;
        let mut output = Vec::new();
        let mut display = display::Display::start(&mut output, true, false)?;
        let saved = json!({
            "baseGame": {"scenarioId": SCENARIO_ID, "single_mode_chara_id": 7, "umaId": 102902, "turn": 0},
            "pioneer": {"stage": "train"}
        })
        .to_string();
        let cases = [
            ("event", 1, false, false, false),
            ("train", 1, false, false, true),
            ("train", 0, true, true, false),
            ("train", 0, true, false, true),
            ("train", 1, true, false, false),
        ];
        for (stage, turn, stale, same_contents, interrupts) in cases {
            let mut session = Session::new(stale.then(|| dir.clone()))?;
            session.active = Some((7, 102902));
            session.last_turn = Some(0);
            session.last_contents = Some(saved.clone());
            session.luck = session
                .luck
                .prepare(luck::tests::training(1)?, &Value::Null, &mut json!({}))?
                .context("缺少首份观测")?;
            let contents = if same_contents {
                saved.clone()
            } else {
                json!({
                    "baseGame": {"scenarioId": SCENARIO_ID, "single_mode_chara_id": 7, "umaId": 102902, "turn": turn},
                    "pioneer": {"stage": stage, "mutated": true}
                })
                .to_string()
            };
            let raw = RawFrame {
                kind: FrameKind::ThisTurn,
                contents,
            };
            let result = session.process(&raw, &engine, &mut display);
            if stale {
                assert!(result.is_none());
            } else {
                assert_eq!(result.context("缺少不完整帧错误")?.payload["type"], "error");
            }
            let history = json!({"history": {"actions": [{"turn": 1, "command_id": 101}]}});
            let mut extra = json!({});
            session.luck.prepare(luck::tests::training(2)?, &history, &mut extra)?;
            assert_eq!(extra["pure_luck_delta"].is_number(), !interrupts);
            if interrupts {
                assert_eq!(extra["luck"]["previous_choice"], "unmatched");
                assert_eq!(extra["skill_gain_total"], 0);
            }
        }
        Ok(())
    }
}

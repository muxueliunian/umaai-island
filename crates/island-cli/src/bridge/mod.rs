//! 独立常驻 JSON Lines 进程。每一行都是独立请求，只有静态资源跨请求共享。

mod decide;
mod init;

use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use island_core::game::restore::RestoreError;
use serde::Serialize;
use serde_json::{Value, json};

pub(crate) use decide::{FrameOutput, FrameStats, Preview, RecentDecision};
pub(crate) use init::Engine;

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    InvalidRequest,
    UnsupportedDeck,
    IncompleteState,
    ConstraintConflict,
    PanelMismatch,
    InternalError,
}

#[derive(Debug, Serialize)]
pub(crate) struct Failure {
    kind: Kind,
    pub(crate) message: String,
    pub(crate) details: Value,
}

impl Failure {
    fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            details: json!({}),
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(Kind::InvalidRequest, message)
    }

    fn conflict(error: anyhow::Error) -> Self {
        Self::new(Kind::ConstraintConflict, format!("{error:#}"))
    }
}

impl From<RestoreError> for Failure {
    fn from(err: RestoreError) -> Self {
        let kind = match err {
            RestoreError::Incomplete(_) => Kind::IncompleteState,
            RestoreError::Unsupported(_) => Kind::UnsupportedDeck,
            RestoreError::Conflict(_) => Kind::ConstraintConflict,
        };
        Self::new(kind, err.to_string())
    }
}

impl From<serde_json::Error> for Failure {
    fn from(err: serde_json::Error) -> Self {
        Self::invalid(format!("请求 JSON 格式或字段无效，{err}"))
    }
}

impl From<anyhow::Error> for Failure {
    fn from(err: anyhow::Error) -> Self {
        Self::new(Kind::InternalError, format!("决策出错，{err:#}"))
    }
}

fn dispatch(engine: &mut Option<Engine>, mut req: Value) -> Result<(Value, bool), Failure> {
    let fields = req.as_object_mut().ok_or_else(|| Failure::invalid("请求应为对象"))?;
    if !matches!(fields.remove("id"), Some(Value::String(ref id)) if !id.trim().is_empty()) {
        return Err(Failure::invalid("id 必须是非空字符串"));
    }
    let cmd = fields.remove("cmd").ok_or_else(|| Failure::invalid("缺少 cmd"))?;
    let body = match cmd.as_str() {
        Some("init") => {
            if engine.is_some() {
                return Err(Failure::invalid("已初始化，切换数据根须启动新进程"));
            }
            let (ready, body) = Engine::load(serde_json::from_value(req)?)?;
            *engine = Some(ready);
            body
        }
        Some("shutdown") if fields.is_empty() => return Ok((json!({}), true)),
        Some(kind @ ("decide_train" | "decide_plan")) => {
            let engine = engine.as_ref().ok_or_else(|| Failure::invalid("尚未 init"))?;
            engine.decide(req, kind == "decide_plan")?
        }
        _ => return Err(Failure::invalid("无效命令或参数")),
    };
    Ok((body, false))
}

fn respond(engine: &mut Option<Engine>, line: &[u8]) -> (Value, bool) {
    let request = serde_json::from_slice::<Value>(line);
    let id = request
        .as_ref()
        .ok()
        .and_then(|v| v["id"].as_str())
        .unwrap_or_default()
        .to_owned();
    let correlation = request.as_ref().ok().and_then(|v| v.get("correlation")).cloned();
    let result = catch_unwind(AssertUnwindSafe(|| dispatch(engine, request?)))
        .unwrap_or_else(|_| Err(Failure::new(Kind::InternalError, "请求处理异常，本次决策已取消")));
    let (mut body, done) = match result {
        Ok((mut value, done)) => {
            value["ok"] = json!(true);
            (value, done)
        }
        Err(error) => (json!({"ok": false, "error": error}), false),
    };
    body["id"] = json!(id);
    if let Some(correlation) = correlation {
        body["correlation"] = correlation;
    }
    (body, done)
}

/// 串行处理标准输入的 v1 JSON Lines 请求，每行响应后立即刷新标准输出。
pub fn run_bridge() -> io::Result<()> {
    let mut engine = None;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().split(b'\n') {
        let (response, done) = respond(&mut engine, &line?);
        serde_json::to_writer(&mut stdout, &response)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
        if done {
            break;
        }
    }
    Ok(())
}

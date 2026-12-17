//! 发布渠道尚未配置。此入口只报告版本和本地运行方式，不发起更新请求。

use std::process::ExitCode;

fn main() -> ExitCode {
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!("island-ai {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    eprintln!("无人岛启动器尚未接入发布渠道。请在仓根运行 cargo run --release --offline --bin island -- --help");
    ExitCode::FAILURE
}

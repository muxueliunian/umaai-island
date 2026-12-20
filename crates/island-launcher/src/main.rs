//! 从启动器目录定位小黑板、无人岛二进制与数据，不接入网络更新。

use std::io::{self, IsTerminal, Write};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        result => {
            if let Err(error) = result {
                eprintln!("无法启动台服无人岛 AI，{error}");
            }
            if std::env::args_os().len() == 1 && io::stdin().is_terminal() && io::stderr().is_terminal() {
                eprint!("按回车退出。");
                let _ = io::stderr().flush();
                let _ = io::stdin().read_line(&mut String::new());
            }
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<bool> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("island-ai {}", env!("CARGO_PKG_VERSION"));
        return Ok(true);
    }
    let exe = std::env::current_exe()?;
    let root = exe.parent().ok_or_else(|| io::Error::other("缺少启动器目录"))?;
    let binary = root.join("bin").join(format!("island{}", std::env::consts::EXE_SUFFIX));
    if !binary.is_file() {
        return Err(io::Error::other(format!("缺少 {}", binary.display())));
    }
    let mut command = Command::new(binary);
    command.arg("online");
    if !args.iter().any(|a| a == "--root") {
        command.arg("--root").arg(root);
    }
    if !args.iter().any(|a| a == "--data-root") {
        command.arg("--data-root").arg(root.join("island-data"));
    }
    Ok(command.args(args).status()?.success())
}

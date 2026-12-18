//! 无人岛离线实验工具。各子命令从仓根读取资产。

mod audit;
mod bench;
mod report;

use std::path::Path;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.split_first() {
        None => help(),
        Some((cmd, rest)) => match cmd.as_str() {
            "-h" | "--help" => help(),
            _ if matches!(rest, [arg] if arg == "--help" || arg == "-h") => help(),
            "bench" => return bench::run(Path::new("."), rest),
            "audit-capture" => return audit::run(Path::new("."), rest),
            "compare" => {
                let [base, candidate] = rest else {
                    bail!("compare 需要基准和候选两个 JSON 文件");
                };
                return report::compare(base, candidate);
            }
            _ => bail!("未知命令 {cmd}，用 --help 查看用法"),
        },
    }
    Ok(())
}

fn help() {
    println!("island-tools bench [--profile 名称|all] [--trainer random|island|search] [--runs N] [--seed S]");
    println!(
        "                   [--search-n N] [--darc|--no-darc] [--island-config 覆盖文件] [--threads T] [--out JSON]"
    );
    println!("默认全部档位、基策、种子 1 起每档一局。搜索预算为 0 时使用基策。线程数只控制局间并发。");
    println!("island-tools compare <基准.json> <候选.json>    按档位和种子配对计算候选减基准");
    println!("island-tools audit-capture --input <文件或目录>    按服别统计实录面板和赛果粉丝误差");
}

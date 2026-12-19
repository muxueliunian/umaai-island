//! 无人岛离线实验工具。各子命令从仓根读取资产。

mod audit;
mod bench;
mod profile;
mod report;

use std::path::Path;

use anyhow::{Result, bail};
use island_core::IslandGame;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Server {
    Jp,
    Tw,
}

impl Server {
    fn configure_new_game(self, game: &mut IslandGame) -> Result<()> {
        match self {
            Self::Jp => Ok(()),
            Self::Tw => game.use_taiwan_training(),
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.split_first() {
        None => help(),
        Some((cmd, rest)) => match cmd.as_str() {
            "-h" | "--help" => help(),
            _ if matches!(rest, [arg] if arg == "--help" || arg == "-h") => help(),
            "bench" => return bench::run(Path::new("."), rest),
            "audit-capture" => return audit::run(Path::new("."), rest),
            "profile-root" | "profile-stages" | "profile-allocs" => return profile::run(Path::new("."), cmd, rest),
            "compare" => return report::compare(rest),
            _ => bail!("未知命令 {cmd}，用 --help 查看用法"),
        },
    }
    Ok(())
}

fn help() {
    println!("island-tools bench [--server jp|tw] [--decks 卡组文件.json] [--profile 名称|all]");
    println!("                   [--trainer random|island|search] [--runs N] [--seed S]");
    println!(
        "                   [--search-n N] [--darc|--no-darc] [--island-config 覆盖文件] [--threads T] [--out JSON]"
    );
    println!("默认日服、benchmark/decks.json 全部档位、基策、种子 1 起每档一局。");
    println!("搜索预算为 0 时使用基策。线程数只控制局间并发。");
    println!("--search-stats 在每局附加搜索统计，仅限正预算且关闭 D-ARC 的搜索。");
    println!("island-tools profile-root|profile-stages|profile-allocs [--profile 名称] [--seed S] [--out JSON]");
    println!("                   [--turn T] [--stage train|plan]    默认 default_tucker、种子 1、T1 行动");
    println!("profile-root 和 profile-stages 支持 --repeat N。profile-root 和 profile-allocs 支持 --search-n N。");
    println!("list_actions 在 profile-stages 中只计阶段内候选枚举耗时。");
    println!("profile-allocs 测公开 Game::list_actions，包含返回 Vec 的分配。");
    println!("profile-allocs 需 --features profile-allocs，显式指定预算时加测根搜索。");
    println!("该特性会给全进程增加原子计数开销。正式墙钟计时须用未启用该特性的普通 Release。");
    println!("可设 --max-rollout-allocs N、--max-rollout-bytes N 和 --max-preview-allocs N，均计入 realloc。");
    println!("island-tools compare [--common-seeds] <基准.json> <候选.json>    按档位和种子计算候选减基准");
    println!("默认每档种子必须完全一致。--common-seeds 仅比较每档共同种子，任一档无交集即报错。");
    println!("island-tools audit-capture --input <文件或目录>    按服别统计实录面板和赛果粉丝误差");
}

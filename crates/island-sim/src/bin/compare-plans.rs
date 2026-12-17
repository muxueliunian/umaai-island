//! 配对比较第二期建设计划。在仓根运行，输出到标准输出。

use std::path::Path;

use anyhow::{Context, Result, bail};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut seed = 42;
    let mut runs = 16;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seed" => {
                let value = args.next().context("--seed 缺少起始种子")?;
                seed = value.parse().context("起始种子须为 u64")?;
            }
            "--runs" => {
                let value = args.next().context("--runs 缺少样本数")?;
                runs = value.parse().context("样本数须为正整数")?;
            }
            "--help" | "-h" => {
                println!("compare-plans [--seed 起始种子] [--runs 样本数]（默认 42、16）");
                return Ok(());
            }
            _ => bail!("未知参数 {arg}，用 --help 查看用法"),
        }
    }
    island_sim::bench::compare_plans(Path::new("."), seed, runs, std::io::stdout().lock())
}

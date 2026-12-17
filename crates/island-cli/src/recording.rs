//! 连续对照离线实录。输入是脱敏文件，输出固定一行 JSON 供回归读取。

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use island_core::IslandData;
use island_core::game::replay::verify_recording;
use umaai::Config;
use umaai_core::Data;

use super::DATA_ROOT;

pub(super) fn run(args: Vec<String>) -> Result<()> {
    let (file, through) = match args.as_slice() {
        [file] => (file, 78),
        [file, flag, n] if flag == "--through" => (file, n.parse::<u8>().context("回放终点必须是整数")?),
        _ => anyhow::bail!("用法 island replay <实录.json> [--through 1–78]"),
    };
    ensure!((1..=78).contains(&through), "回放终点必须是 1–78");
    let bytes = std::fs::read(file).with_context(|| format!("读取回放文件 {file}"))?;
    Data::init(DATA_ROOT)?;
    let config = Config::load_from_data_root(DATA_ROOT, None)?;
    let data = Arc::new(IslandData::load(DATA_ROOT)?);
    let result = verify_recording(&bytes, through, &config, data)?;
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}

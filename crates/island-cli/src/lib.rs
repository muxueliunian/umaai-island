//! 台服无人岛的桥接进程与 URA 小黑板共用同一套还原、面板校验和搜索。

mod bridge;
mod luck;
mod online;

use anyhow::{Result, bail};
use umaai_core::Data;

pub use bridge::run_bridge;
pub use online::run_online;

/// 按完整设施目标编号显示设施、等级与路线。调用前须初始化引擎数据。
pub fn target_label(target: u16) -> Result<String> {
    let name = match target / 100 {
        kind @ 101..=105 => Data::get()?.consts.train_name(usize::from(kind - 101)),
        106 => "海之家".to_owned(),
        _ => bail!("未知设施编号 {target}"),
    };
    let route = match target % 10 {
        0 => "",
        1 => " 本能路线",
        2 => " 熟练路线",
        _ => bail!("未知设施路线 {target}"),
    };
    let level = target / 10 % 10;
    Ok(format!("{name} Lv{level}{route}（{target}）"))
}

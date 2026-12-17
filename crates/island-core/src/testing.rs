//! 仓内测试与示例的路径入口。静态表缺失时由调用方报告加载错误。

use std::path::{Path, PathBuf};

/// 以本 crate 的清单位置定位独立剧本仓，工作目录不影响结果。
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// 剧本资产、双配置和引擎静态表所在目录。
pub fn data_dir() -> PathBuf {
    repo_root().join("data")
}

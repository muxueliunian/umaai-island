//! 独立常驻 JSON Lines 进程。

fn main() -> std::io::Result<()> {
    island_cli::run_bridge()
}

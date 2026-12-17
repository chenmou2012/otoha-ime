//! 监听 Linux systemd 用户单元模板变化，避免增量编译复用过期内容。
//!
//! 许可证：GPL-3.0-or-later

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/systemd/otoha-worker.service");
}

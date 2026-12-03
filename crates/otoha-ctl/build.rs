//! 监听编译期更新源与受信任公钥环境变量变化，避免增量编译复用过期签名配置。
//!
//! 许可证：GPL-3.0-or-later

fn main() {
    println!("cargo:rerun-if-env-changed=OTOHA_UPDATE_BASE_URL");
    println!("cargo:rerun-if-env-changed=OTOHA_UPDATE_PUBKEYS_JSON");
    println!("cargo:rerun-if-env-changed=OTOHA_UPDATE_PGP_KEYS_JSON");
    println!("cargo:rerun-if-changed=../../packaging/systemd/otoha-worker.service");
    println!("cargo:rerun-if-changed=../../packaging/systemd/otoha-update.service");
    println!("cargo:rerun-if-changed=../../packaging/systemd/otoha-update.timer");
}

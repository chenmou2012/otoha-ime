//! Otoha 跨平台前端共享纯计算规则与轻量状态核心（零 IO、零网络、零第三方依赖）。
//!
//! 产出静态库与 `include/otoha_session.h` C99 ABI，供 Linux Fcitx5、Windows Weasel 与 macOS IMKit
//! 直接在进程内零延迟复用，避免三端重复实现导致的行为漂移。
//!
//! 许可证：GPL-3.0-or-later

pub mod clock;
pub mod context_store;
pub mod en_turn;
pub mod ffi;
pub mod policy;
pub mod punct;
pub mod session_fsm;
pub mod text;

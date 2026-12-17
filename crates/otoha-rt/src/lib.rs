//! Otoha 核心纯推理库（`otoha-rt`）。
//!
//! 编译期绝对零网络、零异步、零 IPC、零 SQLite、零 ONNX Runtime，仅支持 OMP v2.0 纯原生 SIMD SafeTensors 推理、
//! 可选稀疏 JumpReLU SAE 特征补丁、DualEngram、LexiconQueryEngine、全拼 A*、OLP v1.0 与 ORP v1.0。
//!
//! 许可证：GPL-3.0-or-later

pub mod engine;
pub mod learning;
pub mod package;
pub mod paths;

pub use engine::{compose as composer, lexicon, neural as inference, pinyin, rules, tools};
pub use otoha_protocol::{messages as protocol, types as config};
pub use package::{archive as omp_archive, manifest as model_spec};

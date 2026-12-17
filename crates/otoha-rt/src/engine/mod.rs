//! 平台无关输入推理核心引擎：词库、拼音/双拼切分、神经 Beam 搜索、端到端组句与内置工具。
//!
//! 许可证：GPL-3.0-or-later

pub mod compose;
pub mod lexicon;
pub mod neural;
pub mod pinyin;
pub mod rules;
pub mod tools;

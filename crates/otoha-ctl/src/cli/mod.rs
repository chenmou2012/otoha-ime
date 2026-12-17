//! `otohactl` 命令行参数定义、输出模式与顶层分发（薄型控制壳，直连本地守护进程 Unix Socket）。
//!
//! 许可证：GPL-3.0-or-later

mod dispatch;

use crate::{
    error::{CtlError, CtlResult},
    ipc,
};
use clap::{Parser, Subcommand};
use otoha_protocol::types::UpdateProgressEvent;
use serde_json::{Value, json};
use std::io::{self, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Human,
    Json,
    JsonStream,
}

impl OutputMode {
    pub fn is_machine(self) -> bool {
        matches!(self, Self::Json | Self::JsonStream)
    }
}

/// Otoha 音羽输入法统一命令行控制工具（薄型 Unix Socket 壳，零网络依赖）。
#[derive(Debug, Parser)]
#[command(
    name = "otohactl",
    version,
    about = "Otoha 音羽输入法命令行控制工具（直连 otoha-runtime 守护进程 + Linux systemd --user 托管）"
)]
pub struct Cli {
    /// 输出单行结构化 JSON
    #[arg(long, global = true)]
    pub json: bool,

    /// 输出 NDJSON 流式进度事件与最终结果
    #[arg(long, global = true)]
    pub json_stream: bool,

    /// 覆盖默认本地 Unix Socket 路径
    #[arg(long, visible_alias = "socket", global = true)]
    pub endpoint: Option<String>,

    #[command(subcommand)]
    pub command: Commands,
}

impl Cli {
    pub fn output_mode(&self) -> OutputMode {
        if self.json_stream {
            OutputMode::JsonStream
        } else if self.json {
            OutputMode::Json
        } else {
            OutputMode::Human
        }
    }

    pub fn resolved_endpoint(&self) -> String {
        self.endpoint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(ipc::default_endpoint)
    }
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// 单次聚合获取引擎、配置、模型、SAE 补丁、词库/规则包、方案、服务与更新状态快照
    Snapshot {
        #[arg(long)]
        tray: bool,
    },
    /// 查看本地 otoha-runtime 运行状态
    Status,
    /// 一站式体检（推理引擎、OMP v2.0 模型、内嵌词库、Fcitx5 插件与服务状态）
    Doctor,
    /// 管理 Linux otoha-runtime 后台服务与 systemd --user 托管
    Service {
        #[command(subcommand)]
        action: ServiceCmd,
    },
    /// 管理本地与在线 OMP v2.0 模型及每模型稀疏 JumpReLU SAE 特征补丁
    Model {
        #[command(subcommand)]
        action: ModelCmd,
    },
    /// 管理本地与官方在线 .olp 扩展词库包
    Lexicon {
        #[command(subcommand)]
        action: LexiconCmd,
    },
    /// 管理本地与官方在线 .orp 可编程规则包
    Rule {
        #[command(subcommand)]
        action: RuleCmd,
    },
    /// 读写主配置 config.json
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    /// 查看或切换全拼/双拼输入方案及自定义双拼键位
    Scheme {
        #[command(subcommand)]
        action: SchemeCmd,
    },
    /// 管理用户自定义短语表
    Phrases {
        #[command(subcommand)]
        action: PhrasesCmd,
    },
    /// 查询、导出或清空本地零明文打字统计
    Stats {
        #[command(subcommand)]
        action: StatsCmd,
    },
    /// 查看或切换严格无痕隐私模式（ZDR）
    Privacy {
        #[command(subcommand)]
        action: PrivacyCmd,
    },
    /// 管理本地用户输入习惯学习记录
    Learning {
        #[command(subcommand)]
        action: LearningCmd,
    },
    /// 管理本地 OpenPGP 加密输入诊断语料采集
    Trace {
        #[command(subcommand)]
        action: TraceCmd,
    },
    /// 管理守护进程内建 6h 更新服务、在线目录、公告与可选匿名遥测
    Update {
        #[command(subcommand)]
        action: UpdateCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum ServiceCmd {
    /// 确保 otoha-runtime 在线（离线时按 systemd --user / 直接模式拉起并重试）
    Ensure {
        #[arg(long)]
        quiet: bool,
    },
    /// 启动 otoha-runtime
    Start,
    /// 平滑停止 otoha-runtime
    Stop,
    /// 平滑重启 otoha-runtime
    Restart,
    /// 查看服务与内建后台轮询状态
    Status,
    /// 安装并启用 systemd --user 单元（自动清理旧版 otoha-update.timer）
    Install,
    /// 停用并清理用户级 systemd 单元
    Uninstall,
    /// 安全重载或重启 Linux Fcitx5 前端
    ReloadFrontend {
        #[arg(long)]
        restart: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModelCmd {
    /// 列出本地已安装模型
    List,
    /// 列出已验签在线目录中的官方模型
    Remote,
    /// 导入本地 .omp 模型包或目录
    Import {
        path: String,
        #[arg(long)]
        switch: bool,
    },
    /// 从签名目录下载指定模型（省略 MODEL_ID 取官方首选）并导入
    Install {
        model_id: Option<String>,
        #[arg(long)]
        no_switch: bool,
    },
    /// 热切换活跃模型
    Switch { model_id: String },
    /// 回滚至上次自动更新前的上一版本模型
    Rollback,
    /// 解除手动模型钉选，恢复跟随官方首选
    Unpin,
    /// 管理每 OMP v2.0 模型专属稀疏 JumpReLU SAE 特征补丁
    Patch {
        #[command(subcommand)]
        action: ModelPatchCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModelPatchCmd {
    /// 列出已安装的 SAE 特征补丁（含模型内嵌与受管外部补丁）
    List {
        /// 仅列出指定 OMP 模型的补丁；省略则返回全部已安装模型
        #[arg(long)]
        model: Option<String>,
    },
    /// 校验并导入 .sae_patch.safetensors 到对应 OMP 模型的受管目录
    Import {
        /// 源 .sae_patch.safetensors 文件路径
        path: String,
        /// 目标 OMP 模型 ID（省略时自动按 checkpoint_sha256 匹配本地模型）
        #[arg(long)]
        model: Option<String>,
        /// 仅导入暂不激活（默认导入后立即激活）
        #[arg(long)]
        no_activate: bool,
    },
    /// 为指定模型热激活某条 SAE 补丁（可传入 `__embedded__` 或外部 patch_id）
    Use {
        patch_id: String,
        /// 目标 OMP 模型 ID（省略时使用当前活跃模型）
        #[arg(long)]
        model: Option<String>,
    },
    /// 停用指定模型的 SAE 特征补丁（恢复纯原版零扰动推理）
    Disable {
        /// 目标 OMP 模型 ID（省略时使用当前活跃模型）
        #[arg(long)]
        model: Option<String>,
    },
    /// 删除指定模型的一条外部 SAE 补丁（内嵌补丁不可删除）
    Remove {
        patch_id: String,
        /// 目标 OMP 模型 ID（省略时使用当前活跃模型）
        #[arg(long)]
        model: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum LexiconCmd {
    List,
    Remote,
    Import {
        path: String,
        #[arg(long)]
        no_enable: bool,
    },
    Install {
        lexicon_id: String,
        #[arg(long)]
        no_enable: bool,
    },
    Remove { lexicon_id: String },
}

#[derive(Debug, Subcommand)]
pub enum RuleCmd {
    List,
    Remote,
    Import {
        path: String,
        #[arg(long)]
        no_enable: bool,
    },
    Install {
        rule_id: String,
        #[arg(long)]
        no_enable: bool,
    },
    Remove { rule_id: String },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    Get { key: Option<String> },
    Set { key: String, value: String },
    Patch {
        #[arg(long)]
        stdin: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SchemeCmd {
    List,
    Use { scheme_id: String },
    Keymap {
        #[command(subcommand)]
        action: KeymapCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeymapCmd {
    Get,
    Set {
        #[arg(long)]
        stdin: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum PhrasesCmd {
    List,
    Save {
        #[arg(long)]
        stdin: bool,
    },
    Import {
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        merge: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum StatsCmd {
    Show {
        #[arg(long, default_value = "today")]
        range: String,
    },
    Export {
        #[arg(long, default_value = "today")]
        range: String,
        #[arg(long, default_value = "json")]
        format: String,
    },
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum PrivacyCmd {
    Status,
    On,
    Off,
}

#[derive(Debug, Subcommand)]
pub enum LearningCmd {
    Status,
    Enable,
    Disable,
    List {
        #[arg(long)]
        query: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    Forget {
        pinyin_key: String,
        word: String,
    },
    Clear {
        #[arg(long)]
        include_stats: bool,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    AppModes {
        #[command(subcommand)]
        action: AppModeCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum AppModeCmd {
    List,
    Set { app: String, mode: String },
    Reset { app: Option<String> },
}

#[derive(Debug, Subcommand)]
pub enum TraceCmd {
    Status,
    ValidateKey {
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        stdin: bool,
    },
    Enable {
        #[arg(long)]
        pubkey_file: String,
    },
    Disable {
        #[arg(long)]
        discard_buffer: bool,
    },
    Flush,
    Clear {
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum UpdateCmd {
    Status,
    Consent {
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        allow_check: bool,
        #[arg(long)]
        allow_telemetry: bool,
        #[arg(long)]
        auto_model: Option<bool>,
        #[arg(long)]
        if_undecided: bool,
    },
    Deny {
        #[arg(long)]
        if_undecided: bool,
    },
    Settings {
        #[arg(long)]
        stdin: bool,
    },
    Check,
    Run {
        #[arg(long)]
        force: bool,
    },
    Progress,
    Announcements,
    DismissAnnouncement { id: String },
    DownloadApp { version: String },
    Apply {
        version: Option<String>,
        #[arg(long)]
        relaunch_studio: bool,
    },
    Telemetry {
        #[command(subcommand)]
        action: TelemetryCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum TelemetryCmd {
    Status,
    Enable,
    Disable,
    ResetId,
    Preview,
}

pub(crate) fn emit_progress(mode: OutputMode, ev: &UpdateProgressEvent) {
    match mode {
        OutputMode::JsonStream => {
            let line = json!({ "event": "progress", "data": ev });
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        OutputMode::Human => {
            eprintln!("[{}/{}] {:.1}% {}", ev.kind, ev.stage, ev.percent, ev.message);
        }
        OutputMode::Json => {}
    }
}

pub(crate) fn emit_result(mode: OutputMode, value: &Value, human_summary: Option<&str>) {
    let mut out = io::stdout().lock();
    match mode {
        OutputMode::Json => {
            let _ = writeln!(out, "{value}");
        }
        OutputMode::JsonStream => {
            let line = json!({ "event": "result", "data": value });
            let _ = writeln!(out, "{line}");
        }
        OutputMode::Human => {
            if let Some(text) = human_summary {
                let _ = writeln!(out, "{text}");
            } else {
                let pretty =
                    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
                let _ = writeln!(out, "{pretty}");
            }
        }
    }
    let _ = out.flush();
}

pub fn emit_error(mode: OutputMode, err: &CtlError) {
    match mode {
        OutputMode::Json => {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{}", err.to_json_value());
            let _ = out.flush();
        }
        OutputMode::JsonStream => {
            let line = json!({
                "event": "error",
                "code": err.code.as_str(),
                "error": err.message,
            });
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        OutputMode::Human => {
            eprintln!("错误 [{}]: {}", err.code.as_str(), err.message);
        }
    }
}

pub fn run_cli(cli: Cli) -> CtlResult<()> {
    dispatch::dispatch(cli)
}

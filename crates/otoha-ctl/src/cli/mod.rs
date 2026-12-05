//! `otohactl` 命令行参数定义、输出模式与顶层分发。
//!
//! 许可证：GPL-3.0-or-later

mod handlers;
mod stdio_server;

use crate::{
    error::{CtlError, CtlResult},
    ipc,
    updater::types::UpdateProgressEvent,
};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::io::{self, Write};

/// 输出格式模式。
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

/// Otoha 音羽输入法统一控制面命令行工具。
#[derive(Debug, Parser)]
#[command(
    name = "otohactl",
    version,
    about = "Otoha 音羽输入法统一控制面（服务托管、模型管理、配置、体检与签名更新）"
)]
pub struct Cli {
    /// 输出单行结构化 JSON（适用于脚本与 Otoha Studio）
    #[arg(long, global = true)]
    pub json: bool,

    /// 输出 NDJSON 流式进度事件与最终结果（供 Studio 实时驱动进度条）
    #[arg(long, global = true)]
    pub json_stream: bool,

    /// 覆盖默认本地 IPC 地址（Unix Socket 或 Windows Named Pipe）
    #[arg(long, global = true)]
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
    /// 单次聚合获取引擎、配置、模型、方案、服务与更新状态快照
    Snapshot {
        /// 仅返回托盘菜单所需的精简快照
        #[arg(long)]
        tray: bool,
    },
    /// 查看本地 otoha-runtime 运行状态
    Status,
    /// 一站式体检（推理引擎、模型、系统服务与更新签名公钥环）
    Doctor,
    /// 管理 otoha-runtime 后台服务与三端原生服务注册
    Service {
        #[command(subcommand)]
        action: ServiceCmd,
    },
    /// 管理本地与在线 .omp 模型仓库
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
    /// 读写主配置 config.json（在线经 IPC，离线持锁原子更新）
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
    /// 管理本地用户输入习惯学习记录（状态、开关、列表、单条遗忘与一键物理清除）
    Learning {
        #[command(subcommand)]
        action: LearningCmd,
    },
    /// 管理高危开发者选项：本地 OpenPGP 加密输入诊断语料采集（全栈零私钥接触）
    Trace {
        #[command(subcommand)]
        action: TraceCmd,
    },
    /// 管理在线签名目录、模型自动热更新、公告、定时任务与匿名遥测
    Update {
        #[command(subcommand)]
        action: UpdateCmd,
    },
    /// 内部长驻管道模式（供 Otoha Studio 复用单进程，读 stdin NDJSON、写 stdout NDJSON）
    #[command(hide = true, name = "serve-stdio")]
    ServeStdio,
}

#[derive(Debug, Subcommand)]
pub enum ServiceCmd {
    /// 确保 otoha-runtime 在线（离线时按平台拉起并重试，超阈值弹系统通知）
    Ensure {
        /// 静默模式（压制失败桌面通知，常用于脚本或受控测试）
        #[arg(long)]
        quiet: bool,
    },
    /// 启动 otoha-runtime
    Start,
    /// 平滑停止 otoha-runtime
    Stop,
    /// 平滑重启 otoha-runtime
    Restart,
    /// 查看平台服务与更新定时器托管状态
    Status,
    /// 安装并启用当前平台的原生服务与定时更新定义
    Install {
        /// 同时启用定时更新任务（默认仅在已完成联网授权时启用）
        #[arg(long)]
        enable_timer: bool,
    },
    /// 停用并清理当前平台的原生服务与定时更新定义
    Uninstall,
    /// 安全重载或重启输入法前端（Linux 端自动识别 KDE Wayland KWin 托管以避免失联）
    ReloadFrontend {
        /// 替换共享插件后执行完整重启（默认仅热重载配置与主题）
        #[arg(long)]
        restart: bool,
    },
    /// Windows 端定位并 UAC 拉起官方卸载向导
    UninstallApp,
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
        /// 导入成功后立即热激活
        #[arg(long)]
        switch: bool,
    },
    /// 从签名目录下载指定模型（省略 MODEL_ID 取官方首选）并导入
    Install {
        model_id: Option<String>,
        /// 仅下载导入至本地仓库，不自动切换为活跃模型
        #[arg(long)]
        no_switch: bool,
    },
    /// 热切换活跃模型并同步更新手动钉选保护
    Switch { model_id: String },
    /// 回滚至上次自动更新前的上一版本模型
    Rollback,
    /// 解除手动模型钉选，恢复跟随官方首选
    Unpin,
}

#[derive(Debug, Subcommand)]
pub enum LexiconCmd {
    /// 列出本地已安装的 .olp 扩展词库包
    List,
    /// 列出已验签官方目录中的扩展词库包
    Remote,
    /// 导入本地 .olp 归档或词库目录（默认自动启用）
    Import {
        path: String,
        /// 仅导入到本地仓库，暂不自动启用
        #[arg(long)]
        no_enable: bool,
    },
    /// 从官方签名目录下载指定词库包并安装启用
    Install {
        lexicon_id: String,
        /// 仅下载导入到本地仓库，暂不自动启用
        #[arg(long)]
        no_enable: bool,
    },
    /// 卸载指定扩展词库包并移出启用列表
    Remove { lexicon_id: String },
}

#[derive(Debug, Subcommand)]
pub enum RuleCmd {
    /// 列出本地已安装的 .orp 规则包及熔断健康态
    List,
    /// 列出已验签官方目录中的规则包
    Remote,
    /// 导入本地 .orp 归档或规则目录（默认自动启用）
    Import {
        path: String,
        /// 仅导入到本地仓库，暂不自动启用
        #[arg(long)]
        no_enable: bool,
    },
    /// 从官方签名目录下载指定规则包并安装启用
    Install {
        rule_id: String,
        /// 仅下载导入到本地仓库，暂不自动启用
        #[arg(long)]
        no_enable: bool,
    },
    /// 卸载指定规则包并清理配置
    Remove { rule_id: String },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// 查看当前配置（可选指定单个顶层字段键名）
    Get { key: Option<String> },
    /// 设置单个配置项（值支持 JSON 字面量或字符串）
    Set { key: String, value: String },
    /// 从标准输入读取 JSON 补丁并增量应用至主配置
    Patch {
        #[arg(long)]
        stdin: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SchemeCmd {
    /// 列出全部内置及自定义输入方案
    List,
    /// 切换当前活跃输入方案
    Use { scheme_id: String },
    /// 读写自定义双拼键位映射
    Keymap {
        #[command(subcommand)]
        action: KeymapCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeymapCmd {
    /// 读取自定义双拼键位 JSON
    Get,
    /// 从标准输入保存自定义双拼键位 JSON
    Set {
        /// 从标准输入读取键位映射 JSON
        #[arg(long)]
        stdin: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum PhrasesCmd {
    /// 列出全部用户自定义短语
    List,
    /// 从标准输入覆盖保存用户短语列表 JSON
    Save {
        /// 从标准输入读取短语 JSON 数组
        #[arg(long)]
        stdin: bool,
    },
    /// 从标准输入导入 Rime / TSV 格式短语文本
    Import {
        /// 从标准输入读取短语纯文本
        #[arg(long)]
        stdin: bool,
        /// 与现有用户短语合并而非覆盖
        #[arg(long)]
        merge: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum StatsCmd {
    /// 查看指定时间范围的零明文统计报表
    Show {
        /// 统计范围（today / 7d / 30d / all）
        #[arg(long, default_value = "today")]
        range: String,
    },
    /// 导出脱敏打字统计（JSON 或 CSV）
    Export {
        /// 统计范围（today / 7d / 30d / all）
        #[arg(long, default_value = "today")]
        range: String,
        /// 导出格式（json / csv）
        #[arg(long, default_value = "json")]
        format: String,
    },
    /// 清空全部本地脱敏打字统计
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum PrivacyCmd {
    /// 查看严格无痕隐私模式与学习数据状态
    Status,
    /// 开启全局隐私模式（严格无痕 ZDR：不读不写学习库、不写统计、清零跨会话缓存）
    On,
    /// 关闭全局隐私模式，恢复既有学习记录与设置
    Off,
}

#[derive(Debug, Subcommand)]
pub enum LearningCmd {
    /// 查看用户习惯学习状态与本地数据库占用
    Status,
    /// 启用用户输入习惯学习
    Enable,
    /// 停用用户输入习惯学习
    Disable,
    /// 列出并检索自动学习词条（隐私模式下不读取）
    List {
        /// 按拼音、简拼或汉字关键字过滤
        #[arg(long)]
        query: Option<String>,
        /// 单页返回条数上限（默认 100）
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// 分页起始偏移量
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// 单条遗忘指定自动学习词条并写入防复活墓碑
    Forget {
        /// 规范拼音键（空格或撇号分隔，如 "yin yu" 或 "yin'yu"）
        pinyin_key: String,
        /// 要遗忘的简体词条文本
        word: String,
    },
    /// 物理清除全部自动学习记录（保留手动自定义短语）
    Clear {
        /// 同时清空本地零明文打字统计（stats.sqlite3）
        #[arg(long)]
        include_stats: bool,
        /// 跳过交互确认直接执行
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// 管理按应用自动学习与手动固定的初始中英文模式
    AppModes {
        #[command(subcommand)]
        action: AppModeCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum AppModeCmd {
    /// 列出已学习及手动固定初始中英文态的应用
    List,
    /// 设定指定应用的初始中英文模式（auto 自动学习 / zh 固定中文 / en 固定英文）
    Set {
        /// 应用标识（如 alacritty、code、com.apple.Terminal）
        app: String,
        /// 目标模式：auto / zh / en
        mode: String,
    },
    /// 重置单个或全部应用的自动学习中英文统计（保留手动固定偏好）
    Reset {
        /// 指定应用标识；留空则重置全部应用的自动学习统计
        app: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum TraceCmd {
    /// 查看加密输入诊断语料采集状态、公钥指纹、敏感词拦截计数与磁盘占用
    Status,
    /// 校验 OpenPGP 公钥（支持文件或标准输入，严格拒绝私钥块）
    ValidateKey {
        /// OpenPGP 公钥文件路径（.asc / .pub / .gpg）
        #[arg(long)]
        file: Option<String>,
        /// 从标准输入读取 ASCII Armored 公钥文本
        #[arg(long)]
        stdin: bool,
    },
    /// 交互式高危启用：展示完整采集清单与私钥保管警告，并执行真实 10 秒倒计时确认
    Enable {
        /// OpenPGP 公钥文件路径（.asc / .pub / .gpg）
        #[arg(long)]
        pubkey_file: String,
    },
    /// 关闭加密输入诊断语料采集
    Disable {
        /// 直接丢弃并清零未落盘内存缓冲（默认先将已有非隐私缓冲加密落盘后再停止）
        #[arg(long)]
        discard_buffer: bool,
    },
    /// 立即将内存中待落盘的非隐私缓冲经敏感词拦截与 OpenPGP 公钥加密落盘
    Flush,
    /// 一键彻底删除全部密文分片并清零内存缓冲
    Clear {
        /// 确认执行不可逆物理清除
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum UpdateCmd {
    /// 查看更新状态、已验签目录与有效公告快照
    Status,
    /// 提交首次联网隐私授权（支持命令行参数或 --stdin JSON）
    Consent {
        /// 从标准输入读取授权 JSON
        #[arg(long)]
        stdin: bool,
        /// 允许联网检查签名更新与官方公告
        #[arg(long)]
        allow_check: bool,
        /// 允许每日至多一次 6 字段匿名活跃统计
        #[arg(long)]
        allow_telemetry: bool,
        /// 是否允许兼容推荐模型自动热更新
        #[arg(long)]
        auto_model: Option<bool>,
        /// 仅在用户尚未做过联网授权决策时写入（避免升级安装覆盖既有偏好）
        #[arg(long)]
        if_undecided: bool,
    },
    /// 快捷设为完全离线模式并停用定时更新任务
    Deny {
        /// 仅在用户尚未做过联网授权决策时写入（避免升级安装覆盖既有偏好）
        #[arg(long)]
        if_undecided: bool,
    },
    /// 从标准输入读取更新设置补丁并增量更新
    Settings {
        #[arg(long)]
        stdin: bool,
    },
    /// 仅拉取验签更新目录，不自动修改本地模型或下载安装包
    Check,
    /// 手动执行完整一轮更新（验签目录 + 特性开关同步 + 兼容模型热更新 / Windows 预下载）
    Run {
        #[arg(long)]
        force: bool,
    },
    /// OS 定时器静默入口（未授权或锁冲突直接退出码 0）
    Tick,
    /// 列出当前适用的有效公告
    Announcements,
    /// 折叠指定 ID 的公告
    DismissAnnouncement { id: String },
    /// Windows 端下载并校验指定版本安装程序
    DownloadApp { version: String },
    /// Windows 端拉起已校验安装器；Linux/macOS 打印推荐升级命令
    Apply {
        version: Option<String>,
        /// 安装完成后自动重新拉起 Otoha Studio
        #[arg(long)]
        relaunch_studio: bool,
    },
    /// 查看或开关当前平台的后台定时更新任务
    Timer {
        #[command(subcommand)]
        action: TimerCmd,
    },
    /// 管理可选匿名活跃统计
    Telemetry {
        #[command(subcommand)]
        action: TelemetryCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum TimerCmd {
    /// 查看当前平台后台更新定时器状态
    Status,
    /// 启用后台更新定时器
    Enable,
    /// 停用后台更新定时器
    Disable,
}

#[derive(Debug, Subcommand)]
pub enum TelemetryCmd {
    /// 查看匿名活跃统计开关与随机 ID 状态
    Status,
    /// 开启每日一次 6 字段匿名活跃统计
    Enable,
    /// 关闭匿名活跃统计并清除本机随机 ID
    Disable,
    /// 重置本机随机 UUIDv4 标识
    ResetId,
    /// 预览匿名心跳将上报的 6 个字段（不发请求）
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
                let pretty = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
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

/// 解析命令行参数并执行。
pub async fn run_cli(cli: Cli) -> CtlResult<()> {
    if matches!(cli.command, Commands::ServeStdio) {
        return stdio_server::run_serve_stdio(cli.endpoint).await;
    }
    handlers::dispatch(cli).await
}

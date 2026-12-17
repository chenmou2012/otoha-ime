---
title: 命令行参考（otohactl 与 otoha-runtime）
description: otohactl 统一控制面命令行工具与 otoha-runtime 底层引擎原语的完整子命令、参数与机器可读输出参考。
---

# 命令行参考（`otohactl` 与 `otoha-runtime`）

Otoha 将命令行操作拆分为两个职责清晰的可执行文件：

- **`otohactl`**（零网络薄 CLI 入口）：直连 `otoha-runtime` Unix Socket 执行模型/SAE 补丁/词库/规则管理、配置读写、习惯学习、隐私模式、更新控制与体检，以及 Linux `systemd --user` 服务管理。**Otoha Studio 通过 `otoha-protocol` 同样直连同一守护进程套接字**，因此 CLI 与图形界面状态完全一致。
- **`otoha-runtime`**（唯一常驻守护进程）：装配纯推理核心 `otoha-rt`、本地存储 `otoha-storage` 与隔离联网模块 `otoha-updater`，同时提供 `infer [--sae-patch <path>]`、`check`、`import`、`unpack-omp`、`benchmark` 等离线原语子命令。

## 全局参数与输出模式

以下全局参数适用于所有 `otohactl` 子命令：

| 参数 | 说明 |
| :--- | :--- |
| `--json` | 输出单行结构化 JSON，适合 Shell 脚本与 `jq` 解析 |
| `--json-stream` | 输出 NDJSON 流式进度事件（`{"event":"progress",...}`）与最终结果（`{"event":"result",...}`），用于长耗时下载或导入任务 |
| `--endpoint <ADDR>` | 覆盖默认本机 IPC 地址（Linux/macOS Unix Domain Socket 或 Windows 命名管道） |
| `-h`, `--help` | 查看当前层级子命令与参数说明 |
| `-V`, `--version` | 打印 `otohactl` 版本号 |

::: tip 脚本化集成建议
在自动化脚本或状态栏插件中调用 `otohactl` 时，建议始终附带 `--json`。发生错误时，`--json` 同样会输出包含稳定错误码 `code` 的 JSON 对象并返回非零退出码。
:::

## 状态查询与健康体检

| 命令 | 说明 |
| :--- | :--- |
| `otohactl status` | 查看本地 `otoha-runtime` 是否在线、活跃模型与当前方案 |
| `otohactl snapshot [--tray]` | 一次性聚合返回引擎、配置、模型、方案、服务与更新状态；`--tray` 仅返回托盘所需的精简字段 |
| `otohactl doctor` | 逐项检查推理引擎连接、本地模型完整性、原生系统服务与内置 OpenPGP 公钥环 |

```bash
# 快速排障：确认守护进程在线并输出完整体检结果
otohactl doctor

# 在脚本中以 JSON 提取当前活跃模型
otohactl --json status | jq -r '.active_model'
```

## 服务托管与前端重载（`service`）

| 命令 | 说明 |
| :--- | :--- |
| `otohactl service ensure [--quiet]` | 确保 `otoha-runtime` 在线；若未启动则按平台拉起并重试，`--quiet` 压制失败桌面通知 |
| `otohactl service start` | 启动 `otoha-runtime` 后台服务 |
| `otohactl service stop` | 平滑停止 `otoha-runtime` |
| `otohactl service restart` | 平滑重启 `otoha-runtime` |
| `otohactl service status` | 查看 Linux `systemd --user` 守护进程与内置后台轮询状态 |
| `otohactl service install` | 安装并启用 Linux `systemd --user` 守护进程单元（`otoha-worker.service`） |
| `otohactl service uninstall` | 停用并清理用户级 `systemd` 服务定义 |
| `otohactl service reload-frontend [--restart]` | 安全重载 Fcitx5 前端配置与主题；替换共享插件后加 `--restart` 执行完整重启（自动兼容 KDE Wayland KWin 托管） |

## 三包资产管理：`model`、`lexicon` 与 `rule`

Otoha V2 将神经模型（`.omp`）、领域扩展词库（`.olp`）与可编程规则包（`.orp`）分为三套对等子命令。

::: code-group
```bash [模型（.omp）与 SAE 补丁]
# 查看本地已安装模型 / 已验签在线目录
otohactl model list
otohactl model remote

# 导入本地 OMP v2.0 .omp 归档或解压目录，并立即热切换
otohactl model import ./otoha-v2-flash-1217-w4dec-i8.omp --switch

# 从签名目录下载官方首选模型（或指定 model_id）并激活
otohactl model install
otohactl model install otoha-v2-pro-1215-w4i8 --no-switch

# 热切换、回滚与解除钉选
otohactl model switch <model_id>
otohactl model rollback
otohactl model unpin

# 每模型绑定的稀疏 JumpReLU 特征补丁管理（sae_patch.safetensors）
otohactl model patch list [--model <model_id>]
otohactl model patch import ./my-fix.sae_patch.safetensors [--model <model_id>]
otohactl model patch use <patch_id> [--model <model_id>]
otohactl model patch disable [--model <model_id>]
otohactl model patch remove <patch_id> [--model <model_id>]
```

```bash [词库包（.olp）]
# 查看本地 / 在线扩展词库包
otohactl lexicon list
otohactl lexicon remote

# 导入本地 .olp 包（默认自动启用；加 --no-enable 仅入库）
otohactl lexicon import ./medical-cn.olp
otohactl lexicon import ./medical-cn.olp --no-enable

# 从官方签名目录下载安装或卸载
otohactl lexicon install <lexicon_id> [--no-enable]
otohactl lexicon remove <lexicon_id>
```

```bash [规则包（.orp）]
# 查看本地规则包与熔断健康状态 / 在线目录
otohactl rule list
otohactl rule remote

# 导入本地 .orp 规则包（默认自动启用）
otohactl rule import ./dev-snippets.orp [--no-enable]

# 从官方签名目录下载安装或卸载
otohactl rule install <rule_id> [--no-enable]
otohactl rule remove <rule_id>
```
:::

## 配置、输入方案、短语与本地统计

### 主配置（`config`）

运行时在线时经 IPC 热更新，离线时通过 `config.lock` 持锁原子落盘：

| 命令 | 说明 |
| :--- | :--- |
| `otohactl config get [key]` | 读取全部配置或单个顶层键（例如 `beam_width`、`page_size`） |
| `otohactl config set <key> <value>` | 修改单个配置项，`<value>` 支持 JSON 字面量（如 `true`、`5`）或字符串 |
| `otohactl config patch --stdin` | 从标准输入读取 JSON 补丁对象并增量合并到主配置 |

### 输入方案与自定义双拼（`scheme`）

| 命令 | 说明 |
| :--- | :--- |
| `otohactl scheme list` | 列出所有内置全拼/双拼方案与自定义方案 |
| `otohactl scheme use <scheme_id>` | 立即切换当前活跃输入方案 |
| `otohactl scheme keymap get` | 导出自定义双拼键位映射 JSON |
| `otohactl scheme keymap set --stdin` | 从标准输入读取并保存自定义双拼键位 JSON |

### 自定义短语（`phrases`）与零明文统计（`stats`）

| 命令 | 说明 |
| :--- | :--- |
| `otohactl phrases list` | 列出当前全部用户自定义短语 |
| `otohactl phrases save --stdin` | 从标准输入读取 JSON 数组并覆盖保存短语表 |
| `otohactl phrases import --stdin [--merge]` | 从标准输入导入 Rime / TSV 格式短语文本；加 `--merge` 合并而非覆盖 |
| `otohactl stats show [--range today\|7d\|30d\|all]` | 查看按时间范围聚合的脱敏打字统计（默认 `today`） |
| `otohactl stats export [--range ...] [--format json\|csv]` | 导出脱敏统计报表（默认 `today`、`json`） |
| `otohactl stats reset` | 清空全部本地脱敏打字统计 |

## 隐私模式、习惯学习与加密诊断采集

### 严格无痕隐私模式（`privacy`）

| 命令 | 说明 |
| :--- | :--- |
| `otohactl privacy status` | 查看当前隐私模式与学习库状态 |
| `otohactl privacy on` | 开启全局严格无痕隐私模式（ZDR）：不读不写学习库、不写统计、清零跨会话缓存 |
| `otohactl privacy off` | 退出隐私模式并恢复既有学习记录 |

### 本地习惯学习与应用初始模式（`learning`）

| 命令 | 说明 |
| :--- | :--- |
| `otohactl learning status` | 查看学习开关状态与 `user_learning.db` 磁盘占用 |
| `otohactl learning enable` / `disable` | 启用或停用纠错驱动习惯学习 |
| `otohactl learning list [--query <关键词>] [--limit 100] [--offset 0]` | 检索本地自动学习词条（隐私模式下拒绝读取） |
| `otohactl learning forget <pinyin_key> <word>` | 单条遗忘词条并写入防复活墓碑（如 `otohactl learning forget "yin yu" 音羽`） |
| `otohactl learning clear [--include-stats] [-y\|--yes]` | 物理清除 `user_learning.db` 及附属文件，保留手动短语；加 `--include-stats` 一并清空 `stats.sqlite3` |
| `otohactl learning app-modes list` | 列出已学习或手动固定初始中英文状态的应用 |
| `otohactl learning app-modes set <app> <auto\|zh\|en>` | 设定指定应用（如 `alacritty`、`code`）的初始中英文模式 |
| `otohactl learning app-modes reset [app]` | 重置单个或全部应用的自动学习中英文权重，保留手动固定偏好 |

### 本地 OpenPGP 加密诊断语料采集（`trace`，默认关闭）

::: warning 开发者高危选项
该功能默认彻底关闭，仅用于用户自愿录制本机脱敏/加密的真实打字诊断样本。推理端只接触用户提供的 OpenPGP **公钥**，全栈零私钥接触；启用时强制经过 10 秒倒计时确认。详见 [隐私架构说明](/security/privacy-architecture#local-encrypted-trace)。
:::

| 命令 | 说明 |
| :--- | :--- |
| `otohactl trace status` | 查看采集开关、当前公钥指纹、敏感词拦截计数与密文分片占用 |
| `otohactl trace validate-key [--file <path> \| --stdin]` | 校验 OpenPGP 公钥格式与加密能力，严格拒绝包含私钥块的文件 |
| `otohactl trace enable --pubkey-file <path>` | 交互式启用：展示完整采集字段清单与私钥保管警告，并执行 10 秒倒计时确认 |
| `otohactl trace disable [--discard-buffer]` | 关闭采集；默认先将剩余非隐私缓冲加密落盘，加 `--discard-buffer` 直接丢弃清零 |
| `otohactl trace flush` | 立即对内存中待落盘缓冲执行敏感词过滤与公钥加密落盘 |
| `otohactl trace clear --yes` | 不可逆物理删除全部本地密文分片并清零内存缓冲 |

## 签名更新、公告、定时器与可选遥测（`update`）

| 命令 | 说明 |
| :--- | :--- |
| `otohactl update status` | 查看联网授权状态、上次验签的更新目录版本与有效公告快照 |
| `otohactl update consent [--stdin] [--allow-check] [--allow-telemetry] [--auto-model <bool>] [--if-undecided]` | 写入首次联网与遥测授权偏好；`--if-undecided` 仅在尚未做过决策时生效 |
| `otohactl update deny [--if-undecided]` | 设为完全离线模式并停用后台定时更新任务 |
| `otohactl update settings --stdin` | 从标准输入读取 JSON 补丁增量修改更新偏好 |
| `otohactl update check` | 仅拉取并验证线上更新目录签名，不自动下载或切换本地模型 |
| `otohactl update run [--force]` | 执行完整一轮签名更新（目录验签、兼容模型热更新或 Windows 预下载）；`--force` 忽略时间间隔限制 |
| `otohactl update tick` | 操作系统定时器静默入口（未授权或锁冲突时安全返回退出码 `0`） |
| `otohactl update announcements` | 列出当前生效的官方公告 |
| `otohactl update dismiss-announcement <id>` | 折叠指定 ID 的公告 |
| `otohactl update download-app <version>` | Windows 端下载并校验指定版本安装程序 |
| `otohactl update apply [version] [--relaunch-studio]` | Windows 端拉起已校验安装包；Linux/macOS 打印对应升级命令 |
| `otohactl update timer {status\|enable\|disable}` | 查看、启用或停用当前平台的后台更新定时器 |
| `otohactl update telemetry {status\|enable\|disable\|reset-id\|preview}` | 管理每日至多一次的 6 字段匿名活跃统计；`preview` 本地打印上报字段而不发起任何请求 |

## 底层引擎原语（`otoha-runtime`）

`otoha-runtime` 面向服务托管、离线模型验收与开发者排障，日常操作请优先使用 `otohactl`：

| 命令 | 说明 |
| :--- | :--- |
| `otoha-runtime serve (--auto \| <MODEL_DIR> \| <MODEL.omp>) [ENDPOINT]` | 启动本地离线推理守护进程并监听本机 IPC 端点 |
| `otoha-runtime check <MODEL_DIR \| MODEL.omp>` | 离线验证模型目录或 `.omp` 归档的结构、清单与校验和完整性 |
| `otoha-runtime import <MODEL_DIR \| MODEL.omp> [TARGET_ID]` | 将模型离线导入本地仓库 |
| `otoha-runtime unpack-omp <MODEL.omp> <DEST_DIR>` | 使用安全解包器（拦截路径穿越、符号链接与体积超限）将 `.omp` 解压至目标目录 |
| `otoha-runtime infer <MODEL_DIR \| MODEL.omp>` | 启动交互式离线命令行推理测试 |

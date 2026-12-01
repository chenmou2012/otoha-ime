# Otoha：跨平台零闪烁 Rime 神经输入法与控制面板

Otoha 采用 **「复用成熟跨平台 Rime 前端（Linux `fcitx5-rime` / Windows 小狼毫 Weasel）+ 同步零闪烁 `librime-otoha` 插件 + 跨平台 Rust 守护进程 `otoha-runtime` + Tauri 2 系统托盘控制面板 `ime/studio/`」** 架构。

```text
应用 → Linux fcitx5-rime / Windows 小狼毫 Weasel
         └─ librime：现有雾凇/双拼组件、Lua、词库
              ├─ otoha_processor：跨句上文边界观察
              └─ otoha_filter：同步零闪烁神经候选 + 未完音节实时补全
         ↔ 本地 IPC（Linux Unix Socket / Windows Named Pipe，3–7 ms）
            otoha-runtime（ONNX v2 INT8 / 热切模型 / 动态配置 / 零明文 SQLite 统计）
         ▲
         └─ ime/studio（Tauri 2 常驻托盘 / 模型热切 / 参数设置 / 脱敏打字统计）
```

## 本机安装与激活（Linux / KDE Wayland）

```sh
bash ime/build.sh
bash ime/install.sh outputs/gated-last-1287614-onnx-v2-int8-001
~/.local/libexec/otoha/otoha-rime-activate
bash ime/studio/install-studio.sh
```

激活后选择 **Rime** 输入法，在 Rime 方案菜单（`Ctrl+grave`）选择 **Otoha 全拼** 或 **Otoha 小鹤双拼**；运行 `~/.local/bin/otoha-studio` 即可打开系统托盘控制面板。Windows 小狼毫接入步骤见 [ime/rime/README-windows.md](rime/README-windows.md)。

## 候选与跟手体验

- **架构级 0 闪烁**：IPC 内聚于 `otoha_filter::Apply()` 同步直出，每次击键严格只渲染 1 次 `InputPanel`，永远屏蔽 Rime 原生 `sentence` 候选。
- **未完音节实时预测（默认开启，可在控制面板热开关）**：敲出未完尾音节（全拼如 `woaixiedaim`、`jint` 或小鹤双拼奇数击键 `woaixpddm`）时，利用 Rime 词典上下文补全 Top-2 尾音节送 Otoha 同步预测，提前直出整句（支持直接空格上屏，补完韵母后 0.05 ms LRU 无缝命中）。
- **词典门控歧义切分与前缀续接**：同长歧义（`方案 / 反感`）与低置信度 `+1` 拆分（`西安 / 先`）按需触发；4 字以上长句首页恒定唯一整句，短词（≤ 3 音节）按分差露出次优整句 `otoha_alt`；选中前缀词 0 ms 切片缓存 Beam 后半句并支持前缀约束续解。
- **零明文隐私原则**：彻底移除输入明文/密文采集功能，绝不落盘任何用户输入的汉字或拼音。仅可选记录按小时与模型聚合的纯数字脱敏统计（`stats.sqlite3`），在密码框、敏感控件及排除应用中自动跳过推理与统计并清零内存缓存。

## 验证

```sh
ORT_DYLIB_PATH="$PWD/.venv/lib/python3.13/site-packages/onnxruntime/capi/libonnxruntime.so.1.24.4" \
OTOHA_TEST_MODEL="$PWD/outputs/gated-last-1287614-onnx-v2-int8-001" \
  cargo test --locked --manifest-path ime/runtime/Cargo.toml
bash ime/build.sh && bash ime/rime/test-isolated.sh
cd ime/studio && pnpm build && cargo test --manifest-path src-tauri/Cargo.toml
```

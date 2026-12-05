# Otoha 前端共享交互状态机接入指南（`SessionFsm` / `otoha_fsm_*`）

`crates/otoha-session` 提供的 `SessionFsm`（C99 ABI：`otoha_fsm_*`）将输入法与操作系统无关的核心交互规则统一收口到纯 Rust（仅依赖 `std`，零 IO、零网络）实现中。Linux Fcitx5 已作为参考薄壳前端完成接入；Windows Weasel 与 macOS IMKit 的现有 C99 ABI 保持 100% 向后兼容，外部维护者可按本指南逐步迁入。

---

## 1. 职责边界

### 由 `SessionFsm` 统一托管
- 编码缓冲与分段状态：`raw`、`seg_start`、`cursor`、`confirmed`、`confirmed_pieces`、`display_preedit`、`prev_syllable_cut`；
- 候选镜像与分页导航：`candidates`、`page_size`、`selected_idx`、`-`/`=`/`PageUp`/`PageDown`/可配置 `,`/`.` 翻页、横排与竖排方向键导航；
- 预编辑光标移动：`Left`/`Right`/`Home`/`End` 以及 `Ctrl+Left`/`Ctrl+Right` 按音节边界跳转；
- 选词与上屏：空格、主/小键盘 `1–9`、小键盘 `0` 顶屏、`[`/`]` 以词定字、标点一键顶屏、空输入智能半角数字/协议冒号与中文全角标点、成对引号状态；
- 整句轮换与停手提示：`Tab`/`Shift+Tab`/反引号轮换计数、`hint_eligible`/`hint_revealed`/`hint_delay_ms` 与定时器到期判定；
- 原地遗忘快捷键：`Ctrl+Delete` / `Shift+Delete` 与 `Shift+BackSpace`（后者仅对自学习词触发，普通词平滑退化为退格）；
- 英文态回合计数与非预编辑直通态前文池按键分类（`Enter` 归档、裸 `BackSpace` 弹字、`Ctrl+A`+删除/方向键/粘贴撤销打断）。

### 由各平台薄壳前端保留
- 宿主事件循环与平台键码翻译（`KeySym` / Win32 VK / macOS `keyCode` → `OtohaFsmKeyEvent`）；
- 密码框/敏感属性检测、应用排除名单与隐私模式门控；
- 裸 `Shift` 短按切换中英文及框架触发键冲突避让（如 Fcitx5 `PreInputMethod`）；
- 与 `otoha-runtime` 的本地 IPC（UDS / Named Pipe）及宿主候选面板/状态栏渲染；
- 共享前文池 `OtohaContextStore` 的调用与宿主 `SurroundingText` 读取。

---

## 2. 生命周期与调用时序

1. **会话创建与销毁**
   - 每个输入上下文（InputContext / Session）创建一个 `OtohaSessionFsm*`：`otoha_fsm_new()`；
   - 销毁时调用 `otoha_fsm_free(fsm)`，Rust `Drop` 自动使用易失写擦除全部敏感字符串缓冲。
2. **隐私保护 / 切窗 / 重置**
   - 密码框或排除应用切入：`otoha_fsm_clear_privacy_and_quotes(fsm)`（清空编码、引号、英文回合、`saw_ctrl_a` 与最近上屏快照），并向后端发送 `session_clear`；
   - 宿主常规 `reset()`：调用 `otoha_fsm_clear_session(fsm)`（**不重置成对引号**，避免宿主在提交中文引号后发 `reset()` 破坏开闭配对）；
   - 窗口失焦 / 切换应用：`otoha_fsm_reset_quotes(fsm)` + `otoha_fsm_reset_saw_ctrl_a(fsm)` + `otoha_fsm_flush_en_turn_chars(fsm)`。
3. **单次按键处理闭环**
   ```text
   平台按键事件
     ├─ 隐私/排除检查 → 命中则 clear_privacy_and_quotes 并放行
     ├─ 裸 Shift 短按切模式 → otoha_fsm_switch_ascii_mode(fsm, !ascii, true)
     └─ 构造 OtohaFsmKeyEvent + OtohaFsmConfig
          └─ out = otoha_fsm_on_key(fsm, ev, &cfg)
               ├─ out.punct_mode_toggled → 刷新状态栏标点图标
               ├─ out.en_turn_report_chars > 0 → 按门限上报 app_mode_event(en)
               ├─ out.direct_ctx_action != NONE → 映射到 otoha_ctx_store_on_*
               ├─ out.aborted → 读取 last_abort_* 上报中止遥测并清面板/发 session_clear
               ├─ out.has_forget → 读取 otoha_fsm_candidate_at(out.forget_candidate_idx) 发 forget_learned_entry，成功后调 otoha_fsm_on_forget_succeeded 再 compose
               ├─ out.commit_kind != NONE → 读取 otoha_fsm_last_commit / pieces / picked 发送学习、遥测、前文、诊断并 commitString
               ├─ out.need_compose → 调 otoha_fsm_prepare_compose 发 compose IPC，收到响应后调 otoha_fsm_apply_compose_response，重绘面板并按返回值排 hint 定时器
               ├─ out.panel_changed → 仅重绘预编辑光标与候选页/高亮，不发 IPC
               └─ out.need_clear_panel → 清面板，按 out.need_notify_session_clear 发 session_clear
   ```
4. **鼠标点击候选**
   - 直接调用 `otoha_fsm_select_candidate(fsm, global_index, NULL, 0, false)`，按返回的 `OtohaFsmOutcome`（锁段续拼 `need_compose` 或整句上屏 `commit_kind`）走与键盘选词完全一致的后处理分支。
5. **停手提示定时器**
   - 定时器触发时调用 `otoha_fsm_on_hint_timer_fired(fsm)`；仅返回 `true` 时发起 `is_cycle_or_hint = true` 的 `compose`。

---

## 3. 字符串视图与内存安全约束

- `OtohaStrView { const char *ptr; size_t len; }` 指向状态机内部 UTF-8 缓冲，**不保证以 `\0` 结尾**；调用方必须以 `(ptr, len)` 构造本地字符串或写入缓冲区。
- `OtohaStrView` 在下一次修改该 `OtohaSessionFsm`（或 `otoha_fsm_free`）前有效；若需跨异步/IPC 持久保存，请立即拷贝并在使用完毕后零化。
- 所有 `otoha_fsm_*` 函数均对空指针和越界索引做防御性检查，绝不跨 FFI 边界 panic。
- 原有 `otoha_map_cn_punctuation`、`otoha_en_turn_*`、`otoha_ipc_*`、`otoha_ctx_store_*` 符号全部保留不变，Windows / macOS 可按模块渐进迁移。

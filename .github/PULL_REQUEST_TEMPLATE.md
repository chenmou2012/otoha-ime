## 变更摘要

<!-- 简要说明本次 PR 解决了什么问题或新增了什么能力 -->

## 关联 Issue

<!-- 如：Closes #123，若无对应 Issue 可省略 -->

## 本地验证

<!-- 请列出已执行的测试或构建命令及结果 -->

- [ ] `cargo test --locked -p otoha-protocol -p otoha-runtime -p otoha-ctl`
- [ ] `cargo clippy --locked --all-targets -p otoha-protocol -p otoha-runtime -p otoha-ctl -- -D warnings`
- [ ] `(cd apps/studio && pnpm install --frozen-lockfile && pnpm build)` 与 `cargo test --locked -p otoha-studio`
- [ ] Linux `cmake -S frontends/fcitx5 ... && ctest --test-dir frontends/fcitx5/build --output-on-failure`（涉及 `frontends/fcitx5/` 或 `frontends/common/` 时）
- [ ] Windows 脚本 UTF-8 BOM 校验（涉及 `packaging/windows/` 时）

## 工程规范与许可确认

- [ ] `crates/otoha-runtime/src/engine/` 与 `crates/otoha-runtime/src/package/` 未引入平台条件编译（`#[cfg(unix/windows/target_os)]`）
- [ ] 未破坏零明文隐私原则（未向磁盘或日志写入用户输入汉字、拼音或按键明文）
- [ ] 新增与修改的源码注释使用清晰简体中文，且未写入性能数字宣称
- [ ] 未硬编码外部私有路径（如 `outputs/`、`.venv/`）
- [ ] 我已阅读 [CONTRIBUTING.md](https://github.com/sakura-madoromi/otoha-ime/blob/main/CONTRIBUTING.md)，确认按仓库许可证（`GPL-3.0-or-later`）贡献本 PR

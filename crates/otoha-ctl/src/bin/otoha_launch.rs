//! Windows 无黑框隐藏进程启动器（GUI 子系统，`CREATE_NO_WINDOW`）。
//!
//! 专供 Windows 计划任务唤醒 `otohactl.exe` 与 `otoha-runtime.exe` 时消除控制台窗口闪烁，
//! 并透传子进程退出码；非 Windows 平台退化为极薄透传执行器以保持全工作区统一编译检查。
//!
//! 许可证：GPL-3.0-or-later

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{
    ffi::OsString,
    process::{Command, ExitCode, Stdio},
};

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.is_empty() {
        return ExitCode::from(2);
    }

    let mut cmd = Command::new(&args[0]);
    cmd.args(&args[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    match cmd.status() {
        Ok(st) => ExitCode::from(st.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(_) => ExitCode::from(1),
    }
}

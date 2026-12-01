//! Windows 控制台黑窗治理。
//!
//! 从 GUI 子系统进程（Tauri 主 exe）spawn 控制台子程序（`cmd` / `ffmpeg` / `node` 等）时，
//! Windows 会为子进程新建一个控制台窗口，表现为主窗口旁边闪出或常驻一个黑色命令行窗口。
//! 统一在 spawn 前调用 [`no_console_window`] 加 `CREATE_NO_WINDOW` 标志即可静默执行。
//!
//! ## 两个层次，别混淆
//!
//! - **子进程黑窗**（本模块解决）：主 exe 拉起的子进程弹窗，用 `CREATE_NO_WINDOW`。
//! - **主 exe 自身黑窗**（本模块不解决）：由 bin crate 根 `main.rs` 的
//!   `windows_subsystem = "windows"` 属性控制。该属性**必须放在 bin 根**，写在 lib/kit
//!   上对最终 exe 无效；且默认只在 release 生效（`not(debug_assertions)`）。
//!   因此日常运行请用 release 构建，debug 构建保留控制台便于看日志。
//!
//! ## 用法
//!
//! ```ignore
//! // std::process::Command
//! let mut cmd = std::process::Command::new("ffmpeg");
//! vc_desktop_kit::process::no_console_window(&mut cmd);
//!
//! // tokio::process::Command：先取 as_std_mut()
//! let mut cmd = tokio::process::Command::new("node");
//! vc_desktop_kit::process::no_console_window(cmd.as_std_mut());
//! ```

/// 给 `std::process::Command` 加 `CREATE_NO_WINDOW`（0x08000000），避免 Windows 下弹黑窗。
///
/// 非 Windows 平台是 no-op，可无条件调用；返回同一个可变引用，便于链式使用。
pub fn no_console_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // 0x08000000 = CREATE_NO_WINDOW：子进程不创建新控制台窗口。
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_is_chainable_and_non_windows_is_noop() {
        let mut cmd = std::process::Command::new("echo");
        let returned: &mut std::process::Command = no_console_window(&mut cmd);
        // 返回同一个引用，便于 `no_console_window(&mut cmd).spawn()` 风格
        assert!(std::ptr::eq(returned, &cmd));
    }
}

# Tauri 2 Windows 平台踩坑经验

> **来源**：2026-12-01 seqlo-media-studio 实战复盘。这些坑都只在 Windows 暴露，Mac 上一切正常——因为 Mac 的 WKWebView 对本地文件更宽容、且没有"控制台子系统弹窗"概念。
>
> **适用对象**：所有基于 Tauri 2 的桌面项目。每个坑都给出「症状 → 根因 → 修法 → 代码片段」。

---

## 坑 1：提交任务后闪黑色命令行窗口

### 症状
提交生成任务（或任何拉起 ffmpeg / node / cmd 的操作）后，主窗口旁边闪出一个黑色命令行窗口，一闪即逝或常驻。

### 根因
Tauri 主 exe 链接了 `/SUBSYSTEM:WINDOWS`（GUI 子系统），但从它 spawn 的**控制台子程序**（`ffmpeg.exe`、`node.exe`、`cmd.exe`）默认会新建控制台窗口。Mac 没有"控制台子系统弹窗"这回事，所以只有 Windows 闪黑窗。

### 修法
spawn 前给 `std::process::Command` 加 `CREATE_NO_WINDOW`（0x08000000）标志。kit 已提供 [`process::no_console_window`](../src/process.rs) 助手，跨平台 no-op：

```rust
use vc_desktop_kit::process::no_console_window;

// std Command
let mut cmd = std::process::Command::new("ffmpeg");
no_console_window(&mut cmd);
cmd.arg("-i").arg("in.mp4").status()?;

// tokio Command：先取 as_std_mut()
let mut cmd = tokio::process::Command::new("node");
no_console_window(cmd.as_std_mut());
cmd.spawn()?;
```

### 两个层次别混淆
- **子进程黑窗**（本坑）：用 `CREATE_NO_WINDOW`。
- **主 exe 自身黑窗**：由 bin crate 根 `main.rs` 的 `#![windows_subsystem = "windows"]` 属性控制。该属性**必须放在 bin 根**，写在 lib/kit 上对最终 exe 无效；默认只在 release 生效（`not(debug_assertions)`）。因此日常运行请用 release 构建，debug 构建保留控制台便于看日志。

### 已接入调用点清单（避免遗漏）
任何 `Command::new(...)` 拉起控制台子程序的位置都要加。常见遗漏点：
- 视频/音频处理链路（ffmpeg 编解码、抽帧、缩略图）
- 启动期编码器探测（`ffmpeg -encoders`）
- 进程树清理（`taskkill /T /F`）
- node sidecar 拉起

---

## 坑 2：Windows 上裸 `"ffmpeg"` Spawn-fail

### 症状
图片/视频生成后，缩略图起不来，task 报错"启动 ffmpeg 生成缩略图失败"。Mac 正常。

### 根因
启动期统一用 `MediaTools::system()`（裸 `"ffmpeg"`）。Mac 开发机 PATH 里有 ffmpeg 能找到；**Windows GUI 主程序拉起时 PATH 通常不含 ffmpeg**（GUI 启动不继承 shell 环境），于是 `Command::new("ffmpeg")` 直接 Spawn-fail。

### 修法
Windows 上从 `resource_dir` 解析随包 externalBin 的绝对路径注入。Tauri 2 的 externalBin 命名形如 `ffmpeg-x86_64-pc-windows-msvc.exe`。

```rust
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// Windows 下解析随包 ffmpeg/ffprobe 绝对路径；非 Windows 恒返回 None。
pub fn bundled_ffmpeg(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    #[cfg(not(target_os = "windows"))]
    { let _ = app; None }
    #[cfg(target_os = "windows")]
    {
        let resource_dir = app.path().resource_dir().ok()?;
        let ffmpeg = find_binary(&resource_dir, "ffmpeg")?;
        let ffprobe = find_binary(&resource_dir, "ffprobe")?;
        Some((ffmpeg, ffprobe))
    }
}

#[cfg(target_os = "windows")]
fn find_binary(dir: &Path, name: &str) -> Option<PathBuf> {
    // 1) Tauri externalBin 命名形如 `ffmpeg-x86_64-pc-windows-msvc.exe`
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let lossy = entry.file_name().to_string_lossy();
            if lossy.starts_with(name) && lossy.ends_with(".exe") {
                return Some(entry.path());
            }
        }
    }
    // 2) 回退：资源目录下直接叫 ffmpeg.exe
    let candidate = dir.join(format!("{name}.exe"));
    if candidate.is_file() { return Some(candidate); }
    None
}
```

注入点（setup 闭包）：
```rust
let media_tools = match bundled_ffmpeg(&handle) {
    Some((ffmpeg, ffprobe)) => MediaTools::new(ffmpeg, ffprobe),
    None => MediaTools::system(),  // Mac / 开发机回退 PATH
};
```

### 对 Mac 零影响
`bundled_ffmpeg()` 在非 Windows 恒 `None`，调用方继续用 `MediaTools::system()`（裸 `"ffmpeg"`），走开发机 PATH——与改动前完全一致。

---

## 坑 3：图片裂图——asset protocol URL scheme 跨平台错误（最隐蔽）

### 症状
文件已落盘、ffmpeg 缩略图也成功生成、task 显示 SUCCESS、素材库有记录，但**图片在 WebView 里裂图**，DevTools Network 显示"无法加载响应数据"。Mac 正常。

### 根因
**Tauri 2 的 asset protocol 在不同平台用不同的 URL scheme**：

| 平台 | asset protocol 的 URL scheme |
|---|---|
| macOS / Linux | `asset://localhost/...` |
| **Windows（WebView2）** | **`http://asset.localhost/...`** |

如果前端硬编码 `asset://localhost/`（只适配 Mac），Windows 的 WebView2 **根本不认 `asset://` scheme**，请求直接失败——不是 403、不是 404，是"无法加载响应数据"。

这是最隐蔽的坑，因为：
- 文件确实保存了（磁盘上有）
- 数据库有记录（素材库显示）
- task 状态正确（SUCCESS）
- 前端代码"看起来"对的（Mac 上能跑）

### 修法
前端 `mediaSrc`（或等价的路径转 URL 函数）按 UA 判断平台 scheme：

```typescript
export function mediaSrc(path: string, desktop = false): string {
  if (!path) return ''
  if (/^(data:|blob:|asset:|https?:)/i.test(path)) return path
  if (!desktop) return path
  // 与壳层 detectWindowsShell 同判据：真壳 + Windows UA。
  const isWindowsShell =
    typeof navigator !== 'undefined' &&
    /Win/i.test(navigator.userAgent || '')
  const prefix = isWindowsShell ? 'http://asset.localhost' : 'asset://localhost'
  return `${prefix}/${encodeURIComponent(path)}`
}
```

### URL 形状必须与 Tauri 的 `convertFileSrc` 逐字一致
整个路径（含开头的 `/`）做一次 `encodeURIComponent`。asset protocol handler 会先剥掉 URI path 的第一个 `/` 再 percent-decode：
- `asset://localhost/%2FUsers%2Fme%2Fa.png` → `/Users/me/a.png`（绝对，scope 命中）
- `asset://localhost/Users/me/a.png` → `Users/me/a.png`（相对，scope 403）

**曾经手写成"逐段编码 + 去掉前导斜杠"，结果真壳里所有本地媒体一律 403**，而浏览器 mock 走 data URI 把这条错链完全盖住了。

### CSP 配套
`tauri.conf.json` 的 `csp` 里 `img-src` 必须同时声明两个 scheme：
```json
"img-src": "'self' asset: http://asset.localhost data: blob:"
```
省略任一个，对应平台的图片就被 CSP 拦截（即使 scope 已授权）。

---

## 坑 4：Windows 路径分隔符混乱——scope 匹配失败

### 症状
右键"在文件管理器打开"打开到错误位置；或 asset protocol 授权了目录但请求仍 403。

### 根因
Tauri dialog 在 Windows 上返回的路径可能混用 `/` 和 `\`（如 `D:/测试工程\.cache/...`）。Rust `PathBuf::to_string_lossy()` **不自动规范化分隔符**，导致：
- `allow_directory(root, true)` 授权的是混合分隔符路径
- asset protocol handler 解析请求路径时按 `\` 规范化
- **scope 匹配失败 → 403**

Mac 上 `/` 是原生分隔符，无此问题。

### 修法
返回路径给前端前、授权 scope 时、传给 explorer 前，统一规范化为 Windows 原生分隔符：

```rust
/// Windows 路径规范化：把 `/` 统一替换成 `\`，避免 asset protocol scope 匹配失败。
/// 非 Windows 平台原样返回（`/` 是原生分隔符）。
fn normalize_path_separators(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    #[cfg(target_os = "windows")]
    { s.replace('/', "\\") }
    #[cfg(not(target_os = "windows"))]
    { s.into_owned() }
}
```

### 必改调用点
- `project_open` 的 `allow_directory` 授权——规范化 root 后再授权
- `asset_thumb` / `asset_media_src` 返回路径——统一规范化
- `reveal_in_explorer` Windows 分支——`explorer /select,{normalized}`

### Windows 的 explorer.exe 对分隔符敏感
`explorer /select,D:/测试工程\.cache\...` 混合分隔符会导致解析失败，打开到"此电脑"或错误位置。必须规范化为 `explorer /select,D:\测试工程\...`。

---

## 坑 5：编译产物路径——GNU vs MSVC 工具链

### 症状
改了 Rust 代码但应用行为没变，怀疑代码没生效。

### 根因
Windows 上 Tauri 项目可能同时配置了 GNU 和 MSVC 两套工具链。启动脚本（`.bat`）指向的产物路径可能与默认 `cargo build` 的产物路径不一致。

### 修法
确认启动脚本指向的 target，用同一 target 编译：
```powershell
# 看启动脚本指向哪
Get-Content 启动桌面端.bat
# 按脚本里的 target 编译（例如 x86_64-pc-windows-gnu）
cargo build --target x86_64-pc-windows-gnu
```

---

## 通用诊断流程（遇到 Windows 裂图/黑窗/路径问题时）

1. **先确认文件是否真的落盘**——直接 `Get-Item` 看磁盘文件大小。如果文件在，问题在前端显示层（坑 3 / 坑 4）；如果文件不在，问题在下载落盘层（坑 2）。
2. **看 DevTools Network 的请求 URL**——scheme 是 `asset://` 还是 `http://asset.localhost`？状态码是 403、404、还是"无法加载响应数据"？
3. **看 stderr 日志**——debug 构建保留控制台，ffmpeg spawn 失败、scope 授权失败都会打印。
4. **Mac 上正常 → 一定是 Windows 专属问题**——按这 5 个坑逐一排查，不要在 Mac 思维下硬调。

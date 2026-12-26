# Desktop Icon Toggle Lite（Rust）

针对“旧版高占用、无响应、强制结束后图标仍隐藏”重写的极简版。纯 Win32，单 exe，无轮询线程、无径向菜单、无额外运行时。

## 下载

GitHub Release：

- https://github.com/SeanWang114514/DesktopIconToggle/releases/tag/v0.3.4

下载后把 `DesktopIconToggle.exe` 和 `DesktopIconToggleWatchdog.exe` 放在同一目录，运行前者。

## 功能

- 托盘图标常驻后台
- 右键托盘菜单：
  - 隐藏图标 / 显示图标（按当前状态动态显示）
  - 开机自启动（开启即静默启动：登录计划任务，最高权限，不弹 UAC）
  - 退出
- 双击桌面**空白处**切换图标显隐
- 双击窗口、桌面图标、任务栏不会触发；只处理 `SysListView32` 桌面且 `LVM_HITTEST` 未命中图标的情况
- 退出时恢复图标
- 自启开关状态写入 `dt_config.json` 的 `autostart_enabled`，下次启动继续记住
- 鼠标闲置 10 秒自动隐藏：默认开启，可在托盘菜单开关，状态写入 `auto_hide_idle`
  - 只在**桌面为前台窗口**时触发；有窗口/全屏应用在前台时不会隐藏
  - 由该功能自动隐藏的图标，鼠标一动立即恢复显示（手动隐藏的不会自动恢复）
- v0.3.4：修复发布包落后于源码导致的旧版下载问题；托盘注册失败时自动重新添加；UAC 无法启动时继续以普通权限运行
- v0.3.3：自动隐藏增加前台判断与鼠标唤醒；手动切换后重置闲置计时；管理员实例会接管已存在的非管理员实例，避免“打开没反应”
- 独立看门狗进程 `DesktopIconToggleWatchdog.exe`：主进程被任务管理器强制结束后，看门狗检测到父进程退出，恢复桌面图标
- v0.3.1：PID 记录 + 卡死实例检测；再次打开时若发现旧实例卡死或无响应，会自动终止旧实例并启动新的托盘实例，不再只弹“已在运行”

## 为什么不会高占用

- 没有 50ms 定时器或后台轮询
- 鼠标钩子只做轻量判断：闲置计时、自动隐藏后的唤醒、左键按下时的桌面空白命中
- 闲置检查每 500ms 一次，且仅在开启自动隐藏时执行
- 桌面命中检测只在左键按下时执行一次
- 看门狗使用 `WaitForSingleObject` 阻塞等待，空闲 CPU 接近 0

## 构建

源码路径含中文时，GNU 工具链需要 ASCII 盘符映射：

```powershell
subst Y: "D:\VibeCoding\双击隐藏图标"
cd Y:\rust-lite
$env:PATH = "D:\fly-island-build-tools\winlibs-16.2.0\extracted\mingw64\bin;" + $env:PATH
$env:CARGO_TARGET_DIR = "C:\dtoggle-lite-target"
rustup run 1.99.1-x86_64-pc-windows-gnu cargo build --release
```

产物：

```text
C:\dtoggle-lite-target\release\desktop-icon-toggle-lite.exe
C:\dtoggle-lite-target\release\watchdog.exe
```

安装时把 `watchdog.exe` 改名为 `DesktopIconToggleWatchdog.exe`，与主程序放在同一目录。主程序找不到独立看门狗时会回退到自身 `--watchdog` 模式。

也可以运行 `build.ps1`。

## 自测

```powershell
rustup run 1.99.1-x86_64-pc-windows-gnu cargo build --release --bin selftest
```

`selftest.exe` 需要管理员权限，测试图标显隐、配置读写、普通/静默自启创建清理，以及“隐藏图标 -> 强制结束父进程 -> 看门狗恢复”的真实场景。

## 目录

```text
rust-lite/
├── src/
│   ├── main.rs       # 托盘、钩子、消息循环
│   ├── desktop.rs    # 桌面 ListView、空白命中、显隐
│   ├── settings.rs   # 配置、日志、自启/静默
│   ├── watchdog.rs   # 强制结束恢复
│   ├── win.rs        # Win32 封装
│   └── bin/selftest.rs
├── Cargo.toml
└── build.rs
```

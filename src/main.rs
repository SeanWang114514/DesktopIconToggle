#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, OpenProcess, TerminateProcess,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, GetWindowThreadProcessId, SendMessageTimeoutW, MSG,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WNDCLASSEXW, LLMHF_INJECTED, SMTO_ABORTIFHUNG, WM_CLOSE,
    WM_DESTROY, WM_LBUTTONDOWN, WM_NCCREATE, WM_NULL,
};

use desktop_icon_toggle_lite::desktop;
use desktop_icon_toggle_lite::settings;
use desktop_icon_toggle_lite::watchdog;
use desktop_icon_toggle_lite::win::{
    add_tray, extract_small_icon, hinstance, is_admin, is_process_elevated, loword, message_box,
    refresh_tray, remove_tray, self_elevate, show_menu, wstr, CREATE_NO_WINDOW, WM_TRAY,
};

const ID_TOGGLE: u32 = 1;
const ID_AUTOSTART: u32 = 2;
const ID_AUTO_HIDE: u32 = 3;
const ID_EXIT: u32 = 4;
const IDLE_HIDE_MS: u64 = 10_000;

const WM_APP_TOGGLE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 2;
const WM_APP_ENSURE_TRAY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 3;
const TRAY: &str = "双击桌面空白显隐图标 · 右键托盘设置";

struct AppState {
    ctl: HWND,
    hicon: HANDLE,
    hook: isize,
    last_click: Option<(Instant, i32, i32)>,
    last_mouse: Instant,
    last_pos: Option<(i32, i32)>,
    auto_hidden: bool,
}

unsafe impl Send for AppState {}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

fn state() -> &'static Mutex<AppState> {
    STATE.get().expect("state initialized")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--watchdog" {
        if let Ok(pid) = args[2].parse::<u32>() {
            watchdog::run(pid);
        }
        return;
    }

    if std::env::var("DT_NO_ADMIN").as_deref() != Ok("1") && !is_admin() {
        if self_elevate() {
            return;
        }
        settings::log("elevation unavailable; continuing without elevation");
    }

    let mutex_name = wstr("DToggleSingleLite");
    let mut mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if mutex.is_null() {
        return;
    }
    if unsafe { GetLastError() } == 183 {
        let pid = read_instance_pid()
            .or_else(find_window_pid)
            .or_else(find_main_pid_by_name);
        let stalled = pid.map(instance_unresponsive).unwrap_or(true);
        let non_admin_peer = pid
            .filter(|peer| *peer != unsafe { GetCurrentProcessId() })
            .map(|peer| is_admin() && !is_process_elevated(peer))
            .unwrap_or(false);
        if stalled || non_admin_peer {
            if let Some(pid) = pid {
                settings::log(&format!(
                    "replacing running instance pid={pid} stalled={stalled} non_admin={non_admin_peer}"
                ));
                terminate_process(pid);
            }
            unsafe {
                let _ = CloseHandle(mutex);
            }
            std::thread::sleep(Duration::from_millis(900));
            mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
            if mutex.is_null() || unsafe { GetLastError() } == 183 {
                desktop::restore_with_retry();
                return;
            }
        } else {
            settings::log("another instance is responsive; exiting");
            let hwnd = desktop_icon_toggle_lite::win::find_window("DesktopIconToggleMain");
            if !hwnd.is_null() {
                unsafe {
                    let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                        hwnd,
                        WM_APP_ENSURE_TRAY,
                        0,
                        0,
                    );
                }
            }
            message_box(
                "程序已经在运行，请查看任务栏右下角的托盘图标。",
                "DesktopIconToggle",
                0x40,
            );
            unsafe {
                let _ = CloseHandle(mutex);
            }
            return;
        }
    }
    write_instance_pid(unsafe { GetCurrentProcessId() });
    let _ = TASKBAR_CREATED.set(unsafe {
        RegisterWindowMessageW(wstr("TaskbarCreated").as_ptr())
    });

    settings::log(&format!(
        "main start pid={} admin={} autostart={}",
        std::process::id(),
        is_admin(),
        settings::autostart_enabled()
    ));
    watchdog::spawn(unsafe { GetCurrentProcessId() });
    desktop::restore_with_retry();

    let instance = hinstance();
    let class = wstr("DesktopIconToggleMain");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(ctl_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: null_mut(),
        hCursor: null_mut(),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: null_mut(),
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        settings::log("class register failed");
        return;
    }

    let ctl = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            wstr("DesktopIconToggle").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if ctl.is_null() {
        settings::log("window create failed");
        return;
    }

    let hicon = extract_small_icon();
    let _ = STATE.set(Mutex::new(AppState {
        ctl,
        hicon,
        hook: 0,
        last_click: None,
        last_mouse: Instant::now(),
        last_pos: desktop::cursor_pos(),
        auto_hidden: false,
    }));

    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL as i32, Some(mouse_hook), null_mut(), 0) };
    if hook.is_null() {
        settings::log("mouse hook failed");
    } else {
        settings::log("mouse hook installed");
        if let Ok(mut state) = state().lock() {
            state.hook = hook as isize;
        }
    }

    if !add_tray(ctl, hicon, TRAY) {
        settings::log("tray add failed");
    }
    start_tray_refresh(ctl, hicon);
    start_idle_watcher();

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    desktop::restore_with_retry();
    let _ = std::fs::remove_file(pid_path());
    settings::log("main exit");
    unsafe {
        let _ = CloseHandle(mutex);
    }
}

fn pid_path() -> std::path::PathBuf {
    settings::exe_dir().join("dt_instance.pid")
}

fn start_tray_refresh(hwnd: HWND, icon: HANDLE) {
    let hwnd = hwnd as isize;
    let icon = icon as isize;
    std::thread::spawn(move || {
        for delay in [300, 1000, 3000, 5000, 10000] {
            std::thread::sleep(Duration::from_millis(delay));
            if refresh_tray(hwnd as HWND, icon as HANDLE, TRAY) {
                settings::log(&format!("tray refresh ok after {delay}ms"));
                return;
            }
        }
        let error = unsafe { GetLastError() };
        settings::log(&format!("tray refresh failed after retries error={error}"));
        message_box(
            "程序已启动，但无法在任务栏托盘创建图标。请重启 Windows 资源管理器后再试。",
            "DesktopIconToggle",
            0x30,
        );
    });
}

fn start_idle_watcher() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let pos = desktop::cursor_pos();
            let (idle, moved, auto_hidden) = match state().lock() {
                Ok(mut state) => {
                    let moved = match pos {
                        Some(pos) if state.last_pos != Some(pos) => {
                            state.last_pos = Some(pos);
                            state.last_mouse = Instant::now();
                            true
                        }
                        _ => false,
                    };
                    (
                        state.last_mouse.elapsed().as_millis() as u64,
                        moved,
                        state.auto_hidden,
                    )
                }
                Err(_) => continue,
            };
            if moved && auto_hidden && desktop::set_icons_visible(true) {
                if let Ok(mut state) = state().lock() {
                    state.auto_hidden = false;
                }
                settings::log("auto-show icons on cursor move");
            }
            if !settings::auto_hide_enabled() {
                continue;
            }
            if idle >= IDLE_HIDE_MS
                && desktop::is_desktop_foreground()
                && desktop::icons_visible()
                && desktop::set_icons_visible(false)
            {
                if let Ok(mut state) = state().lock() {
                    state.auto_hidden = true;
                }
                settings::log("auto-hide icons after 10s idle on desktop");
            }
        }
    });
}

fn read_instance_pid() -> Option<u32> {
    std::fs::read_to_string(pid_path()).ok()?.trim().parse().ok()
}

fn find_window_pid() -> Option<u32> {
    let hwnd = desktop_icon_toggle_lite::win::find_window("DesktopIconToggleMain");
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    (pid != 0).then_some(pid)
}

fn find_main_pid_by_name() -> Option<u32> {
    let name = std::env::current_exe().ok()?.file_name()?.to_string_lossy().to_string();
    let output = std::process::Command::new("tasklist.exe")
        .args(["/FI", &format!("IMAGENAME eq {name}"), "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with('"') {
            continue;
        }
        let pid = line.split(',').next()?.trim_matches('"');
        if let Ok(pid) = pid.parse() {
            return Some(pid);
        }
    }
    None
}

fn write_instance_pid(pid: u32) {
    let _ = std::fs::write(pid_path(), pid.to_string());
}

fn terminate_process(pid: u32) {
    unsafe {
        let process = OpenProcess(0x0001, 0, pid);
        if !process.is_null() {
            let _ = TerminateProcess(process, 1);
            let _ = CloseHandle(process);
        }
    }
}

fn instance_unresponsive(pid: u32) -> bool {
    let hwnd = desktop_icon_toggle_lite::win::find_window("DesktopIconToggleMain");
    if hwnd.is_null() {
        return true;
    }
    let mut owner = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut owner);
    }
    if owner != pid {
        return true;
    }
    let mut result = 0usize;
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            0,
            0,
            SMTO_ABORTIFHUNG,
            800,
            &mut result,
        ) == 0
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 || lparam == 0 {
        return CallNextHookEx(null_mut(), code, wparam, lparam);
    }
    let info = &*(lparam as *const MSLLHOOKSTRUCT);
    let message = wparam as u32;
    if matches!(
        message,
        0x0200 | 0x0201 | 0x0202 | 0x0204 | 0x0205 | 0x020A | 0x020B
    ) {
        let wake = match state().lock() {
            Ok(mut state) => {
                state.last_mouse = Instant::now();
                state.last_pos = Some((info.pt.x, info.pt.y));
                state.auto_hidden
            }
            Err(_) => false,
        };
        if wake && desktop::set_icons_visible(true) {
            if let Ok(mut state) = state().lock() {
                state.auto_hidden = false;
            }
            settings::log("auto-show icons on mouse activity");
        }
    }
    if (info.flags & LLMHF_INJECTED) == 0 && message == WM_LBUTTONDOWN {
        let x = info.pt.x;
        let y = info.pt.y;
        let blank = desktop::is_blank_at(x, y);
        if let Ok(mut state) = state().lock() {
            if blank {
                if let Some((last, px, py)) = state.last_click {
                    if last.elapsed() <= Duration::from_millis(500)
                        && (px - x).abs() <= 15
                        && (py - y).abs() <= 15
                    {
                        state.last_click = None;
                        let _ = windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                            state.ctl,
                            WM_APP_TOGGLE,
                            0,
                            0,
                        );
                    } else {
                        state.last_click = Some((Instant::now(), x, y));
                    }
                } else {
                    state.last_click = Some((Instant::now(), x, y));
                }
            } else {
                state.last_click = None;
            }
        }
    }
    CallNextHookEx(null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn ctl_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => 1,
        WM_TRAY => {
            if loword(lparam) == 0x0205 {
                let visible = desktop::icons_visible();
                let auto = settings::autostart_enabled();
                let auto_hide = settings::auto_hide_enabled();
                let items = [
                    (
                        ID_TOGGLE,
                        false,
                        if visible { "隐藏图标" } else { "显示图标" },
                    ),
                    (0, false, ""),
                    (ID_AUTOSTART, auto, "开机自启动"),
                    (ID_AUTO_HIDE, auto_hide, "闲置10秒自动隐藏（仅桌面）"),
                    (0, false, ""),
                    (ID_EXIT, false, "退出"),
                ];
                match show_menu(hwnd, &items) {
                    ID_TOGGLE => {
                        if let Ok(mut state) = state().lock() {
                            state.auto_hidden = false;
                            state.last_mouse = Instant::now();
                        }
                        desktop::toggle_icons();
                    }
                    ID_AUTOSTART => {
                        let (ok, text) = settings::set_autostart(!settings::autostart_enabled());
                        message_box(&text, "DesktopIconToggle", if ok { 0x40 } else { 0x10 });
                    }
                    ID_AUTO_HIDE => {
                        let (ok, text) = settings::set_auto_hide(!settings::auto_hide_enabled());
                        if ok && !settings::auto_hide_enabled() {
                            if let Ok(mut state) = state().lock() {
                                if state.auto_hidden {
                                    let _ = desktop::set_icons_visible(true);
                                    state.auto_hidden = false;
                                }
                            }
                        }
                        message_box(&text, "DesktopIconToggle", if ok { 0x40 } else { 0x10 });
                    }
                    ID_EXIT => {
                        desktop::restore_with_retry();
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            0
        }
        WM_APP_TOGGLE => {
            if !desktop::is_desktop_foreground() {
                return 0;
            }
            if let Ok(mut state) = state().lock() {
                state.auto_hidden = false;
                state.last_mouse = Instant::now();
            }
            let new_hidden = desktop::toggle_icons();
            settings::log(&format!("double-click toggle hidden={new_hidden}"));
            0
        }
        WM_APP_ENSURE_TRAY => {
            let icon = state()
                .lock()
                .ok()
                .map(|state| state.hicon)
                .unwrap_or(null_mut());
            if refresh_tray(hwnd, icon, TRAY) {
                settings::log("tray icon refreshed on relaunch");
            }
            0
        }
        _ if TASKBAR_CREATED.get().copied() == Some(msg) => {
            let icon = state()
                .lock()
                .ok()
                .map(|state| state.hicon)
                .unwrap_or(null_mut());
            start_tray_refresh(hwnd, icon);
            0
        }
        WM_DESTROY => {
            remove_tray(hwnd);
            if let Ok(state) = state().lock() {
                if state.hook != 0 {
                    let _ = UnhookWindowsHookEx(state.hook as _);
                }
            }
            desktop::restore_with_retry();
            PostQuitMessage(0);
            0
        }
        WM_CLOSE => {
            desktop::restore_with_retry();
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#![windows_subsystem = "windows"]

use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostQuitMessage, RegisterClassExW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WNDCLASSEXW, LLMHF_INJECTED, WM_CLOSE, WM_DESTROY,
    WM_LBUTTONDOWN, WM_NCCREATE,
};

use desktop_icon_toggle_lite::desktop;
use desktop_icon_toggle_lite::settings;
use desktop_icon_toggle_lite::watchdog;
use desktop_icon_toggle_lite::win::{
    add_tray, extract_small_icon, hinstance, is_admin, loword, message_box, remove_tray,
    self_elevate, show_menu, wstr, WM_TRAY,
};

const ID_TOGGLE: u32 = 1;
const ID_AUTOSTART: u32 = 2;
const ID_SILENT: u32 = 3;
const ID_EXIT: u32 = 4;

const WM_APP_TOGGLE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 2;

struct AppState {
    ctl: HWND,
    hicon: HANDLE,
    hook: isize,
    last_click: Option<(Instant, i32, i32)>,
}

unsafe impl Send for AppState {}

static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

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
        let _ = self_elevate();
        return;
    }

    let mutex_name = wstr("DToggleSingleLite");
    let mutex = unsafe { CreateMutexW(null(), 1, mutex_name.as_ptr()) };
    if mutex.is_null() {
        return;
    }
    if unsafe { GetLastError() } == 183 {
        message_box(
            "桌面图标切换已经在运行中（看屏幕右下角托盘图标）",
            "提示",
            0x40,
        );
        unsafe {
            let _ = CloseHandle(mutex);
        }
        return;
    }

    settings::log(&format!(
        "main start pid={} admin={} silent={}",
        std::process::id(),
        is_admin(),
        settings::silent_enabled()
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

    if !add_tray(ctl, hicon, "双击桌面空白显隐图标 · 右键托盘设置") {
        settings::log("tray add failed");
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    desktop::restore_with_retry();
    settings::log("main exit");
    unsafe {
        let _ = CloseHandle(mutex);
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 || lparam == 0 {
        return CallNextHookEx(null_mut(), code, wparam, lparam);
    }
    let info = &*(lparam as *const MSLLHOOKSTRUCT);
    let injected = (info.flags & LLMHF_INJECTED) != 0;
    if !injected && wparam as u32 == WM_LBUTTONDOWN {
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
                let silent = settings::silent_enabled();
                let items = [
                    (
                        ID_TOGGLE,
                        false,
                        if visible { "隐藏图标" } else { "显示图标" },
                    ),
                    (0, false, ""),
                    (ID_AUTOSTART, auto, "开机自启动"),
                    (ID_SILENT, silent, "静默启动"),
                    (0, false, ""),
                    (ID_EXIT, false, "退出"),
                ];
                match show_menu(hwnd, &items) {
                    ID_TOGGLE => {
                        desktop::toggle_icons();
                    }
                    ID_AUTOSTART => {
                        let silent = settings::silent_enabled();
                        let (ok, text) =
                            settings::set_autostart(!settings::autostart_enabled(), silent);
                        message_box(&text, "DesktopIconToggle", if ok { 0x40 } else { 0x10 });
                    }
                    ID_SILENT => {
                        let (ok, text) = settings::set_silent(!settings::silent_enabled());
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
            let new_hidden = desktop::toggle_icons();
            settings::log(&format!("double-click toggle hidden={new_hidden}"));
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

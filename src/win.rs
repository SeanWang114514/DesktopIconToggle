use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, ShellExecuteW, Shell_NotifyIconW, NOTIFYICONDATAW, NIF_ICON, NIF_MESSAGE,
    NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, FindWindowW, GetClassNameW, GetCursorPos,
    LoadIconW, MessageBoxW, PostMessageW, SetForegroundWindow, TrackPopupMenu, IDI_APPLICATION,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

pub const WM_TRAY: u32 = WM_APP + 1;
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn wstr(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (b as u32) << 16 | (g as u32) << 8 | r as u32
}

pub fn class_name(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    unsafe {
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        }
    }
}

pub fn is_admin() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

pub fn is_process_elevated(pid: u32) -> bool {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut token: HANDLE = null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = windows_sys::Win32::Foundation::CloseHandle(process);
        if opened == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION {
            TokenIsElevated: 0,
        };
        let mut size = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = windows_sys::Win32::Foundation::CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

pub fn self_elevate() -> bool {
    let exe = std::env::current_exe().unwrap_or_default();
    let exe = wstr(&exe.to_string_lossy());
    unsafe {
        ShellExecuteW(
            null_mut(),
            wstr("runas").as_ptr(),
            exe.as_ptr(),
            null(),
            null(),
            1,
        ) as isize
            > 32
    }
}

pub fn message_box(text: &str, title: &str, flags: u32) {
    let text = wstr(text);
    let title = wstr(title);
    unsafe {
        let _ = MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), flags);
    }
}

pub fn extract_small_icon() -> HANDLE {
    let exe = std::env::current_exe().unwrap_or_default();
    let exe = wstr(&exe.to_string_lossy());
    unsafe {
        let mut large = null_mut();
        let mut small = null_mut();
        let count = ExtractIconExW(exe.as_ptr(), 0, &mut large, &mut small, 1);
        if count > 0 {
            if !small.is_null() {
                return small as HANDLE;
            }
            if !large.is_null() {
                return large as HANDLE;
            }
        }
        LoadIconW(null_mut(), IDI_APPLICATION as *const u16) as HANDLE
    }
}

pub fn add_tray(hwnd: HWND, icon: HANDLE, tip: &str) -> bool {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon;
    let tip = wstr(tip);
    let count = tip.len().min(127);
    nid.szTip[..count].copy_from_slice(&tip[..count]);
    unsafe { Shell_NotifyIconW(NIM_ADD, &mut nid) != 0 }
}

pub fn refresh_tray(hwnd: HWND, icon: HANDLE, tip: &str) -> bool {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon;
    let tip = wstr(tip);
    let count = tip.len().min(127);
    nid.szTip[..count].copy_from_slice(&tip[..count]);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &mut nid) != 0
            || Shell_NotifyIconW(NIM_ADD, &mut nid) != 0
    }
}

pub fn remove_tray(hwnd: HWND) {
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }
}

pub fn show_menu(hwnd: HWND, items: &[(u32, bool, &str)]) -> u32 {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        for (id, checked, text) in items {
            if *id == 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, null());
                continue;
            }
            let flags = MF_STRING | if *checked { MF_CHECKED } else { 0 };
            let text = wstr(text);
            let _ = AppendMenuW(menu, flags, *id as usize, text.as_ptr());
        }
        let mut pt = POINT { x: 0, y: 0 };
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
        cmd as u32
    }
}

pub fn hinstance() -> windows_sys::Win32::Foundation::HINSTANCE {
    unsafe { GetModuleHandleW(null()) as windows_sys::Win32::Foundation::HINSTANCE }
}

pub fn find_window(class: &str) -> HWND {
    let class = wstr(class);
    unsafe { FindWindowW(class.as_ptr(), null()) }
}

pub fn loword(value: LPARAM) -> u32 {
    (value & 0xFFFF) as u32
}

pub fn hiword(value: WPARAM) -> u16 {
    ((value >> 16) & 0xFFFF) as u16
}

pub fn unused_c_void(_: *mut c_void) {}

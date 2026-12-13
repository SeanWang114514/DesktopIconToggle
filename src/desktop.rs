use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, HWND, LPARAM, POINT, RECT,
};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SendMessageTimeoutW, ShowWindow,
    WindowFromPoint, SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOW,
};

use crate::win::wstr;

const LVM_HITTEST: u32 = 0x1012;
const ERROR_TIMEOUT: u32 = 1460;

#[repr(C)]
struct LvHitTestInfo {
    pt: POINT,
    flags: u32,
    i_item: i32,
    i_sub_item: i32,
}

struct RemoteCache {
    pid: u32,
    process: isize,
    remote: usize,
}

static REMOTE: Mutex<Option<RemoteCache>> = Mutex::new(None);

fn class_name(hwnd: HWND) -> String {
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

unsafe extern "system" fn enum_worker(hwnd: HWND, lparam: LPARAM) -> i32 {
    let found = &mut *(lparam as *mut HWND);
    if IsWindowVisible(hwnd) != 0 && class_name(hwnd) == "WorkerW" {
        let def_view =
            FindWindowExW(hwnd, null_mut(), wstr("SHELLDLL_DefView").as_ptr(), null());
        if !def_view.is_null() {
            let list = FindWindowExW(def_view, null_mut(), wstr("SysListView32").as_ptr(), null());
            if !list.is_null() {
                *found = list;
                return 0;
            }
        }
    }
    1
}

pub fn find_desktop_listview() -> HWND {
    unsafe {
        let progman = FindWindowW(wstr("Progman").as_ptr(), null());
        if !progman.is_null() {
            let def_view =
                FindWindowExW(progman, null_mut(), wstr("SHELLDLL_DefView").as_ptr(), null());
            if !def_view.is_null() {
                let list =
                    FindWindowExW(def_view, null_mut(), wstr("SysListView32").as_ptr(), null());
                if !list.is_null() {
                    return list;
                }
            }
        }
        let mut found: HWND = null_mut();
        EnumWindows(Some(enum_worker), &mut found as *mut HWND as LPARAM);
        found
    }
}

pub fn icons_visible() -> bool {
    let list = find_desktop_listview();
    !list.is_null() && unsafe { IsWindowVisible(list) != 0 }
}

pub fn is_desktop_foreground() -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return false;
    }
    matches!(
        class_name(hwnd).as_str(),
        "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
    )
}

pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    Some((pt.x, pt.y))
}

pub fn set_icons_visible(visible: bool) -> bool {
    let list = find_desktop_listview();
    if list.is_null() {
        return false;
    }
    unsafe {
        ShowWindow(list, if visible { SW_SHOW } else { SW_HIDE });
    }
    true
}

pub fn toggle_icons() -> bool {
    let visible = icons_visible();
    set_icons_visible(!visible);
    !visible
}

pub fn restore_with_retry() -> bool {
    for _ in 0..15 {
        if set_icons_visible(true) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    false
}

fn close_remote(cache: &mut Option<RemoteCache>) {
    if let Some(item) = cache.take() {
        unsafe {
            if item.process != 0 && item.remote != 0 {
                let _ = VirtualFreeEx(
                    item.process as HANDLE,
                    item.remote as *mut c_void,
                    0,
                    MEM_RELEASE,
                );
            }
            if item.process != 0 {
                let _ = CloseHandle(item.process as HANDLE);
            }
        }
    }
}

fn blank_hittest(list: HWND, x: i32, y: i32) -> bool {
    unsafe {
        if IsWindowVisible(list) == 0 {
            return true;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(list, &mut rect) == 0 {
            return true;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(list, &mut pid);
        if pid == 0 {
            return true;
        }
        let need = std::mem::size_of::<LvHitTestInfo>();
        let mut guard = match REMOTE.lock() {
            Ok(guard) => guard,
            Err(_) => return true,
        };
        if guard.as_ref().map(|c| c.pid != pid).unwrap_or(false) {
            close_remote(&mut guard);
        }
        if guard.is_none() {
            let process = OpenProcess(
                PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE,
                0,
                pid,
            );
            if process.is_null() {
                return true;
            }
            let remote = VirtualAllocEx(
                process,
                null(),
                need,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if remote.is_null() {
                let _ = CloseHandle(process);
                return true;
            }
            *guard = Some(RemoteCache {
                pid,
                process: process as isize,
                remote: remote as usize,
            });
        }
        let cache = guard.as_ref().unwrap();
        let info = LvHitTestInfo {
            pt: POINT {
                x: x - rect.left,
                y: y - rect.top,
            },
            flags: 0,
            i_item: 0,
            i_sub_item: 0,
        };
        let mut written = 0usize;
        if WriteProcessMemory(
            cache.process as HANDLE,
            cache.remote as *mut c_void,
            &info as *const _ as *const c_void,
            need,
            &mut written,
        ) == 0
            || written != need
        {
            close_remote(&mut guard);
            return true;
        }
        let mut result = 0usize;
        let ok = SendMessageTimeoutW(
            list,
            LVM_HITTEST,
            0,
            cache.remote as LPARAM,
            SMTO_ABORTIFHUNG,
            200,
            &mut result,
        );
        if ok == 0 {
            if GetLastError() == ERROR_TIMEOUT {
                return true;
            }
            return false;
        }
        (result as i32) < 0
    }
}

pub fn is_blank_at(x: i32, y: i32) -> bool {
    let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
    if hwnd.is_null() {
        return false;
    }
    let class = class_name(hwnd);
    if class == "SysListView32" {
        let list = find_desktop_listview();
        if list.is_null() || hwnd != list {
            return false;
        }
        return blank_hittest(list, x, y);
    }
    if class == "Progman" || class == "WorkerW" || class == "SHELLDLL_DefView" {
        let list = find_desktop_listview();
        if list.is_null() || unsafe { IsWindowVisible(list) == 0 } {
            return true;
        }
        return blank_hittest(list, x, y);
    }
    false
}

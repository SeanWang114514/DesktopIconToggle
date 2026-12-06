use std::os::windows::process::CommandExt;
use std::time::Duration;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};

use crate::desktop;
use crate::settings;
use crate::win::CREATE_NO_WINDOW;

const INFINITE: u32 = 0xFFFF_FFFF;
const SYNCHRONIZE: u32 = 0x0010_0000;

pub fn spawn(parent_pid: u32) {
    let exe = std::env::current_exe().unwrap_or_default();
    let dedicated = exe
        .parent()
        .map(|dir| dir.join("DesktopIconToggleWatchdog.exe"))
        .filter(|path| path.is_file());
    let mut command = if let Some(path) = dedicated {
        std::process::Command::new(path)
    } else {
        let mut command = std::process::Command::new(exe);
        command.arg("--watchdog");
        command
    };
    let result = command
        .arg(parent_pid.to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if result.is_ok() {
        settings::log(&format!("watchdog spawned parent={parent_pid}"));
    } else {
        settings::log(&format!("watchdog spawn failed: {result:?}"));
    }
}

pub fn run(parent_pid: u32) {
    settings::log(&format!("watchdog start parent={parent_pid}"));
    let process = unsafe { OpenProcess(SYNCHRONIZE, 0, parent_pid) };
    if process.is_null() {
        desktop::restore_with_retry();
        settings::log("watchdog parent unavailable, restored");
        return;
    }
    unsafe {
        WaitForSingleObject(process, INFINITE);
        let _ = CloseHandle(process);
    }
    std::thread::sleep(Duration::from_millis(250));
    let ok = desktop::restore_with_retry();
    settings::log(&format!("watchdog parent exited, restore={ok}"));
}

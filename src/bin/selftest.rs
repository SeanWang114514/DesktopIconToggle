use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};

use desktop_icon_toggle_lite::desktop;
use desktop_icon_toggle_lite::settings;
use desktop_icon_toggle_lite::watchdog;
use desktop_icon_toggle_lite::win::{class_name, CREATE_NO_WINDOW};

fn main() {
    let mut failures = 0usize;
    println!("=== desktop-icon-toggle-lite selftest ===");
    println!("admin={}", desktop_icon_toggle_lite::win::is_admin());

    let foreground = unsafe { GetForegroundWindow() };
    if !foreground.is_null() {
        let class = class_name(foreground);
        if !matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
        ) {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetWindowRect(foreground, &mut rect) } != 0 {
                let x = (rect.left + rect.right) / 2;
                let y = (rect.top + rect.bottom) / 2;
                if desktop::is_blank_at(x, y) {
                    failures += 1;
                    println!("FAIL foreground window {class} treated as desktop blank");
                } else {
                    println!("window click rejected: PASS");
                }
            }
        }
    }

    let list = desktop::find_desktop_listview();
    if list.is_null() {
        println!("SKIP desktop listview unavailable");
    } else {
        let before = desktop::icons_visible();
        if !desktop::set_icons_visible(!before) {
            failures += 1;
            println!("FAIL icon toggle");
        } else {
            std::thread::sleep(Duration::from_millis(150));
            let after = desktop::icons_visible();
            if after == before {
                failures += 1;
                println!("FAIL icon visibility unchanged ({after})");
            }
            let _ = desktop::set_icons_visible(before);
        }
    }

    let original_cfg = fs::read_to_string(settings::config_path()).ok();
    let original_auto_hide = settings::auto_hide_enabled();
    let target_auto_hide = !original_auto_hide;
    if !settings::set_auto_hide(target_auto_hide).0
        || settings::auto_hide_enabled() != target_auto_hide
    {
        failures += 1;
        println!("FAIL auto-hide persistence");
    }
    let _ = settings::set_auto_hide(original_auto_hide);
    if let Some(text) = original_cfg {
        let _ = fs::write(settings::config_path(), text);
    } else {
        let _ = fs::remove_file(settings::config_path());
    }

    let _ = settings::set_autostart(false);
    if settings::set_autostart(true).0
        && settings::autostart_enabled()
        && settings::load_autostart_state()
    {
        let (ok, msg) = settings::set_autostart(false);
        if !ok || settings::autostart_enabled() || settings::load_autostart_state() {
            failures += 1;
            println!("FAIL autostart cleanup: {msg}");
        }
    } else {
        failures += 1;
        println!("FAIL silent autostart or persistence");
    }

    // Real forced-kill test: hide icons, start a dummy parent, let watchdog wait,
    // kill the dummy parent, and verify the watchdog restores the icons.
    if !list.is_null() {
        let before = desktop::icons_visible();
        if before && desktop::set_icons_visible(false) {
            let mut dummy = match Command::new("cmd.exe")
                .args(["/c", "ping", "-n", "5", "127.0.0.1", ">nul"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
            {
                Ok(child) => child,
                Err(err) => {
                    failures += 1;
                    println!("FAIL dummy process: {err}");
                    desktop::restore_with_retry();
                    std::process::exit(1);
                }
            };
            let pid = dummy.id();
            let waiter = std::thread::spawn(move || watchdog::run(pid));
            std::thread::sleep(Duration::from_millis(600));
            if !desktop::icons_visible() {
                let _ = dummy.kill();
                let _ = dummy.wait();
                std::thread::sleep(Duration::from_millis(1500));
                let _ = waiter.join();
                if desktop::icons_visible() {
                    println!("watchdog forced-kill restore: PASS");
                } else {
                    failures += 1;
                    println!("FAIL watchdog did not restore");
                }
            } else {
                failures += 1;
                let _ = dummy.kill();
                let _ = dummy.wait();
                println!("FAIL icons were not hidden before watchdog test");
            }
            desktop::restore_with_retry();
        }
    }

    if failures == 0 {
        println!("RESULT: PASS");
    } else {
        println!("RESULT: FAIL ({failures})");
        std::process::exit(1);
    }
}

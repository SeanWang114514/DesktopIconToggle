use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use winreg::enums::{HKEY_CURRENT_USER, KEY_WRITE};
use winreg::RegKey;

use crate::win::CREATE_NO_WINDOW;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "DesktopIconToggle";
const TASK_NAME: &str = "DesktopIconToggle";

static LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    exe_dir().join("dt_config.json")
}

pub fn log_path() -> PathBuf {
    exe_dir().join("dt_debug.log")
}

pub fn log(message: &str) {
    let _guard = LOG_LOCK.lock().ok();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(file, "[{stamp}] {message}");
    }
}

fn load_json() -> Value {
    fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn save_json(value: &Value) -> bool {
    let path = config_path();
    let tmp = path.with_extension("json.tmp");
    let Ok(text) = serde_json::to_string_pretty(value) else {
        return false;
    };
    if fs::write(&tmp, text).is_err() {
        return false;
    }
    match fs::rename(&tmp, &path) {
        Ok(()) => true,
        Err(_) => {
            let _ = fs::remove_file(&path);
            fs::rename(&tmp, &path).is_ok()
        }
    }
}

pub fn launch_command() -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("DesktopIconToggle.exe"));
    format!("\"{}\"", exe.to_string_lossy())
}

fn remove_run_value() {
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_WRITE) {
        let _ = key.delete_value(RUN_VALUE);
    }
}

fn schtasks(args: &[&str]) -> (bool, String) {
    let output = Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(output) => (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).trim().to_string(),
        ),
        Err(err) => (false, err.to_string()),
    }
}

fn task_exists() -> bool {
    schtasks(&["/Query", "/TN", TASK_NAME]).0
}

pub fn autostart_enabled() -> bool {
    let configured = load_json()
        .get("autostart_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    configured || task_exists()
}

pub fn load_autostart_state() -> bool {
    load_json()
        .get("autostart_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn auto_hide_enabled() -> bool {
    load_json()
        .get("auto_hide_idle")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub fn set_auto_hide(enabled: bool) -> (bool, String) {
    let mut value = load_json();
    if let Some(obj) = value.as_object_mut() {
        obj.insert("auto_hide_idle".to_string(), Value::Bool(enabled));
        if !save_json(&value) {
            return (false, "保存自动隐藏设置失败".to_string());
        }
        log(&format!("auto hide idle={enabled}"));
        (
            true,
            if enabled {
                "已开启闲置10秒自动隐藏".to_string()
            } else {
                "已关闭闲置10秒自动隐藏".to_string()
            },
        )
    } else {
        (false, "保存自动隐藏设置失败".to_string())
    }
}

fn save_autostart_state(enabled: bool) {
    let mut value = load_json();
    if let Some(obj) = value.as_object_mut() {
        obj.insert("autostart_enabled".to_string(), Value::Bool(enabled));
        let _ = save_json(&value);
    }
}

pub fn set_autostart(enabled: bool) -> (bool, String) {
    if !enabled {
        remove_run_value();
        let _ = schtasks(&["/Delete", "/F", "/TN", TASK_NAME]);
        save_autostart_state(false);
        log("autostart disabled");
        return (true, "已关闭开机自启动".to_string());
    }

    let (ok, output) = schtasks(&[
        "/Create",
        "/F",
        "/SC",
        "ONLOGON",
        "/RL",
        "HIGHEST",
        "/TN",
        TASK_NAME,
        "/TR",
        &launch_command(),
    ]);
    if ok {
        remove_run_value();
        save_autostart_state(true);
        log("autostart enabled: silent task");
        return (true, "已开启开机自启动（静默启动）".to_string());
    }
    save_autostart_state(false);
    log(&format!("silent autostart failed: {output}"));
    (false, format!("设置开机自启动失败: {output}"))
}

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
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

pub fn silent_enabled() -> bool {
    load_json()
        .get("silent_start")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn save_silent(enabled: bool) -> bool {
    let mut value = load_json();
    if let Some(obj) = value.as_object_mut() {
        obj.insert("silent_start".to_string(), Value::Bool(enabled));
        save_json(&value)
    } else {
        false
    }
}

pub fn launch_command() -> String {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("DesktopIconToggle.exe"));
    format!("\"{}\"", exe.to_string_lossy())
}

fn run_value_exists() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(RUN_VALUE))
        .is_ok()
}

fn write_run_value() -> std::io::Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey(RUN_KEY)?;
    key.set_value(RUN_VALUE, &launch_command())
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
    run_value_exists() || task_exists()
}

pub fn set_autostart(enabled: bool, silent: bool) -> (bool, String) {
    if !enabled {
        remove_run_value();
        let _ = schtasks(&["/Delete", "/F", "/TN", TASK_NAME]);
        log("autostart disabled");
        return (true, "已关闭开机自启动".to_string());
    }

    if silent {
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
            log("autostart enabled: silent task");
            return (true, "已开启开机自启动（静默模式）".to_string());
        }
        log(&format!("silent task failed: {output}"));
        if write_run_value().is_ok() {
            return (
                true,
                "静默任务创建失败，已改用普通自启（启动时会请求管理员权限）".to_string(),
            );
        }
        return (false, format!("设置开机自启动失败: {output}"));
    }

    let _ = schtasks(&["/Delete", "/F", "/TN", TASK_NAME]);
    match write_run_value() {
        Ok(()) => {
            log("autostart enabled: run key");
            (true, "已开启开机自启动".to_string())
        }
        Err(err) => (false, format!("设置开机自启动失败: {err}")),
    }
}

pub fn set_silent(enabled: bool) -> (bool, String) {
    if !save_silent(enabled) {
        return (false, "保存静默启动设置失败".to_string());
    }
    log(&format!("silent start={enabled}"));
    if autostart_enabled() {
        return set_autostart(true, enabled);
    }
    (
        true,
        if enabled {
            "已开启静默启动（开启开机自启动后生效）".to_string()
        } else {
            "已关闭静默启动".to_string()
        },
    )
}

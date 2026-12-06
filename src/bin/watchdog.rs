#![windows_subsystem = "windows"]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pid) = args.get(1).and_then(|text| text.parse::<u32>().ok()) {
        desktop_icon_toggle_lite::watchdog::run(pid);
    }
}

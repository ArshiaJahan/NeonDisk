// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--scan") {
        neondisk_lib::cli_scan(args.get(i + 1).map(|s| s.as_str()).unwrap_or("C:\\"));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--dump") {
        neondisk_lib::cli_dump(&args[i + 1], &args[i + 2]);
        return;
    }
    neondisk_lib::run()
}

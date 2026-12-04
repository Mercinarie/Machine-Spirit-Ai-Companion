// No console window in release builds: the core runs quietly in the background.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    machine_spirit_lib::run();
}

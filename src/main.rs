#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let folder = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    if let Err(e) = pickwright::ui::run(folder) {
        rfd::MessageDialog::new().set_title("Pickwright").set_description(format!("{e:#}")).show();
        std::process::exit(1);
    }
}

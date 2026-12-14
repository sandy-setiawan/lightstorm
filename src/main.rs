// Sembunyikan jendela konsol di build release (Windows).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod editor;
mod file_tree;
mod i18n;
mod kernel;
mod notebook;
mod terminal;

fn main() -> eframe::Result<()> {
    i18n::load();

    // Opsional: `lightstorm <file-atau-folder>`
    let arg = std::env::args_os().nth(1).map(std::path::PathBuf::from);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Lightstorm")
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([600.0, 400.0])
            .with_drag_and_drop(true)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("assets/icon.png tidak valid"),
            ),
        ..Default::default()
    };

    eframe::run_native(
        "Lightstorm",
        options,
        Box::new(move |cc| Ok(Box::new(app::LightstormApp::new(cc, arg)))),
    )
}

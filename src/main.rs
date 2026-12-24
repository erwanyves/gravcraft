//! GravCraft : ouvrir un SVG ou un DXF, régler un calque par couleur, voir le
//! parcours, exporter un G-code GRBL contrôlé.
#![cfg_attr(windows, windows_subsystem = "windows")]

use eframe::egui;
use gravcraft::{app::App, reglages};

fn main() -> eframe::Result {
    let ouvrir = std::env::args_os().nth(1).map(Into::into);
    let mut fenetre = egui::ViewportBuilder::default()
        .with_title("GravCraft")
        .with_app_id("gravcraft")
        // Agrandie : la barre de titre et sa croix restent visibles même sur un
        // petit écran ou avec une forte mise à l'échelle de Windows.
        .with_inner_size([1100.0, 620.0])
        .with_maximized(true)
        .with_min_inner_size([900.0, 500.0]);
    if let Ok(icone) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/gravcraft.png")) {
        fenetre = fenetre.with_icon(icone);
    }
    let options = eframe::NativeOptions { viewport: fenetre, centered: true, ..Default::default() };
    eframe::run_native(
        "GravCraft",
        options,
        Box::new(|cc| {
            let mut app = App::new(&cc.egui_ctx, reglages::chemin(), ouvrir);
            app.accueillir(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

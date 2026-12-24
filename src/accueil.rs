//! Écran d'accueil : une image posée quelques instants sur la fenêtre. Le
//! travail continue dessous, un fichier passé au lancement s'ouvre sans attendre.

use crate::i18n::tr;
use eframe::egui::{self, vec2, Align2, Color32, FontId, Id, LayerId, Order, Rect, Sense, TextureHandle};

const DUREE: f64 = 1.5;
const TAILLE: egui::Vec2 = vec2(720.0, 400.0);
const GRIS: Color32 = Color32::from_rgb(0xb9, 0xc2, 0xd3);

/// Image PNG intégrée au programme.
pub fn image(ctx: &egui::Context, nom: &str, png: &[u8]) -> TextureHandle {
    let i = eframe::icon_data::from_png_bytes(png).expect("image intégrée illisible");
    let pixels = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
    ctx.load_texture(nom, pixels, egui::TextureOptions::LINEAR)
}

pub struct Accueil {
    image: TextureHandle,
    /// Heure de la première image affichée.
    debut: Option<f64>,
}

impl Accueil {
    pub fn new(ctx: &egui::Context) -> Self {
        Accueil { image: image(ctx, "accueil", include_bytes!("../assets/accueil.png")), debut: None }
    }

    /// Faux quand c'est fini : le temps est écoulé, ou un clic ou une touche l'a passé.
    pub fn montrer(&mut self, ctx: &egui::Context) -> bool {
        let (heure, passe) = ctx.input(|i| {
            let touche = i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }));
            (i.time, touche || i.pointer.any_click())
        });
        let reste = *self.debut.get_or_insert(heure) + DUREE - heure;
        if passe || reste <= 0.0 {
            ctx.request_repaint();
            return false;
        }
        let ecran = ctx.screen_rect();
        // Couvre la fenêtre : le clic qui passe l'accueil n'atteint pas un bouton dessous.
        let id = Id::new("accueil");
        egui::Area::new(id).order(Order::Foreground).fixed_pos(ecran.min).show(ctx, |ui| {
            ui.allocate_rect(ecran, Sense::click_and_drag());
        });
        ctx.move_to_top(LayerId::new(Order::Foreground, id));
        let peintre = ctx.layer_painter(LayerId::new(Order::Foreground, id));
        peintre.rect_filled(ecran, 0.0, Color32::from_black_alpha(110));
        let cadre = Rect::from_center_size(ecran.center(), TAILLE);
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        peintre.image(self.image.id(), cadre, uv, Color32::WHITE);
        peintre.text(cadre.min + vec2(321.0, 227.0), Align2::LEFT_BOTTOM, tr("accroche"), FontId::proportional(19.0), GRIS);
        let version = concat!("v", env!("CARGO_PKG_VERSION"));
        peintre.text(cadre.max - vec2(20.0, 16.0), Align2::RIGHT_BOTTOM, version, FontId::proportional(13.0), GRIS);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(reste));
        true
    }
}

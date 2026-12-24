//! Aperçu 2D : zone de travail, dessin importé, ou parcours relu dans le
//! G-code. Ce qui est montré du parcours est ce que la machine fera.

use crate::i18n::tr;
use crate::noyau::calques::Calque;
use crate::noyau::gcode::Trajets;
use crate::noyau::geometrie::Point;
use crate::noyau::programme::Programme;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Shape, Stroke};

const DEPLACEMENT: Color32 = Color32::from_rgb(0xD9, 0x82, 0x2B);
const TETE: Color32 = Color32::from_rgb(0xC6, 0x28, 0x28);

pub fn couleur(hex: &str) -> Color32 {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn clair(c: Color32) -> bool {
    (c.r() as u32 * 299 + c.g() as u32 * 587 + c.b() as u32 * 114) / 1000 > 170
}

/// Suite de mouvements de même nature, bout à bout.
struct Morceau {
    /// None : déplacement, laser éteint.
    couleur: Option<Color32>,
    /// Rang du premier mouvement.
    debut: usize,
    points: Vec<Point>,
}

pub struct Parcours {
    morceaux: Vec<Morceau>,
    pub mouvements: usize,
}

impl Parcours {
    pub fn new(p: &Programme) -> Self {
        // La couleur vient du commentaire « ; Calque #RRGGBB » qui précède.
        let mut reperes = p
            .lignes
            .iter()
            .enumerate()
            .filter_map(|(i, l)| Some((i + 1, couleur(l.strip_prefix("; Calque ")?.get(..7)?))))
            .peekable();
        let mut courante = Color32::BLACK;
        let mut morceaux: Vec<Morceau> = Vec::new();
        for (rang, m) in p.lecture.mouvements.iter().enumerate() {
            while let Some((_, c)) = reperes.next_if(|r| r.0 < m.ligne) {
                courante = c;
            }
            let c = m.emet(true).then_some(courante);
            match morceaux.last_mut() {
                Some(d) if d.couleur == c => d.points.push(m.a),
                _ => morceaux.push(Morceau { couleur: c, debut: rang, points: vec![m.de, m.a] }),
            }
        }
        Parcours { morceaux, mouvements: p.lecture.mouvements.len() }
    }
}

pub enum Contenu<'a> {
    Dessin(&'a Trajets, &'a [Calque]),
    /// Parcours, nombre de mouvements montrés, déplacements visibles.
    Parcours(&'a Parcours, usize, bool),
}

pub struct Vue {
    /// Point (mm) au centre, et pixels par mm.
    centre: Point,
    echelle: f32,
    /// Suit la taille de la fenêtre tant qu'on n'a ni zoomé ni déplacé.
    ajustee: bool,
}

impl Default for Vue {
    fn default() -> Self {
        Vue { centre: (0.0, 0.0), echelle: 1.0, ajustee: true }
    }
}

impl Vue {
    pub fn ajuster(&mut self) {
        self.ajustee = true;
    }

    pub fn montrer(&mut self, ui: &mut egui::Ui, zone: (f64, f64), contenu: Contenu) {
        let (rep, peintre) = ui.allocate_painter(ui.available_size(), egui::Sense::drag());
        let cadre = rep.rect;
        if self.ajustee {
            self.centre = (zone.0 / 2.0, zone.1 / 2.0);
            self.echelle = (cadre.width() / zone.0 as f32).min(cadre.height() / zone.1 as f32) * 0.92;
        }
        if rep.dragged() && rep.drag_delta() != egui::Vec2::ZERO {
            let d = rep.drag_delta() / self.echelle;
            self.centre = (self.centre.0 - d.x as f64, self.centre.1 + d.y as f64);
            self.ajustee = false;
        }
        if let Some(souris) = rep.hover_pos() {
            let (molette, pince) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let facteur = (molette * 0.003).exp() * pince;
            if facteur != 1.0 {
                // Le point sous la souris reste sous la souris.
                let nouvelle = (self.echelle * facteur).clamp(0.02, 2000.0);
                let d = (souris - cadre.center()) * (1.0 / self.echelle - 1.0 / nouvelle);
                self.centre = (self.centre.0 + d.x as f64, self.centre.1 - d.y as f64);
                self.echelle = nouvelle;
                self.ajustee = false;
            }
        }
        let (c, e) = (self.centre, self.echelle as f64);
        let px = move |p: Point| cadre.center() + vec2(((p.0 - c.0) * e) as f32, ((c.1 - p.1) * e) as f32);

        peintre.rect_filled(cadre, 0.0, Color32::from_gray(0xE2));
        let feuille = Rect::from_two_pos(px((0.0, 0.0)), px(zone));
        peintre.rect_filled(feuille, 0.0, Color32::WHITE);
        for (pas, gris) in [(10.0, 0xEE), (100.0, 0xCC)] {
            if pas * self.echelle < 5.0 {
                continue;
            }
            let trait_ = Stroke::new(1.0_f32, Color32::from_gray(gris));
            let visible = feuille.intersect(cadre);
            if !visible.is_positive() {
                break;
            }
            let mut x = feuille.left();
            while x <= visible.right() {
                if x >= visible.left() {
                    peintre.vline(x, visible.y_range(), trait_);
                }
                x += pas * self.echelle;
            }
            let mut y = feuille.bottom();
            while y >= visible.top() {
                if y <= visible.bottom() {
                    peintre.hline(visible.x_range(), y, trait_);
                }
                y -= pas * self.echelle;
            }
        }
        peintre.rect_stroke(feuille, 0.0, Stroke::new(1.5_f32, Color32::from_gray(0x60)), egui::StrokeKind::Middle);

        match contenu {
            Contenu::Dessin(trajets, calques) => {
                for calque in calques {
                    let c = couleur(&calque.couleur).gamma_multiply(if calque.actif { 1.0 } else { 0.2 });
                    for t in trajets.get(&calque.couleur).into_iter().flatten() {
                        tracer(&peintre, cadre, t.iter().map(|&p| px(p)), c, clair(c) && calque.actif);
                    }
                }
            }
            Contenu::Parcours(p, nombre, deplacements) => {
                let mut tete = None;
                for m in p.morceaux.iter().take_while(|m| m.debut < nombre) {
                    let n = (nombre - m.debut + 1).min(m.points.len());
                    tete = Some(m.points[n - 1]);
                    let points = m.points[..n].iter().map(|&q| px(q));
                    match m.couleur {
                        Some(c) => tracer(&peintre, cadre, points, c, clair(c)),
                        None if deplacements => tirets(&peintre, cadre, points),
                        None => {}
                    }
                }
                if let Some(t) = tete.filter(|_| nombre < p.mouvements) {
                    peintre.circle(px(t), 5.0, TETE, Stroke::new(1.5_f32, Color32::WHITE));
                }
            }
        }
        // Origine machine : avant gauche.
        let o = px((0.0, 0.0));
        peintre.line_segment([o, o + vec2(16.0, 0.0)], Stroke::new(2.5_f32, TETE));
        peintre.line_segment([o, o - vec2(0.0, 16.0)], Stroke::new(2.5_f32, Color32::from_rgb(0x2E, 0x7D, 0x32)));
        rep.on_hover_text_at_pointer_delayed(tr("zoom_aide"));
    }
}

trait AideRetardee {
    fn on_hover_text_at_pointer_delayed(self, texte: &str);
}

impl AideRetardee for egui::Response {
    /// Aide seulement souris immobile, pour ne pas gêner la lecture du dessin.
    fn on_hover_text_at_pointer_delayed(self, texte: &str) {
        if self.ctx.input(|i| i.pointer.time_since_last_movement()) > 1.5 {
            self.on_hover_text_at_pointer(texte);
        }
    }
}

fn tracer(peintre: &egui::Painter, cadre: Rect, points: impl Iterator<Item = Pos2>, c: Color32, lisere: bool) {
    // Points à moins d'un demi-pixel du précédent : invisibles, sautés.
    let mut r: Vec<Pos2> = Vec::new();
    let mut dernier = None;
    for p in points {
        if r.last().is_none_or(|q| q.distance_sq(p) > 0.25) {
            r.push(p);
        }
        dernier = Some(p);
    }
    if let (1, Some(p)) = (r.len(), dernier) {
        r.push(p + vec2(1.0, 0.0)); // plus petit qu'un pixel : un point
    } else if let (Some(q), Some(p)) = (r.last_mut(), dernier) {
        *q = p;
    }
    if !Rect::from_points(&r).expand(3.0).intersects(cadre) {
        return;
    }
    if lisere {
        // Couleur claire sur fond blanc : liseré sombre dessous.
        peintre.add(Shape::line(r.clone(), Stroke::new(3.2_f32, Color32::from_gray(0x6B))));
    }
    peintre.add(Shape::line(r, Stroke::new(1.6_f32, c)));
}

fn tirets(peintre: &egui::Painter, cadre: Rect, points: impl Iterator<Item = Pos2>) {
    let points: Vec<Pos2> = points.collect();
    for s in points.windows(2) {
        let long = s[0].distance(s[1]);
        if long < 0.5 || !Rect::from_two_pos(s[0], s[1]).expand(1.0).intersects(cadre) {
            continue;
        }
        let trait_ = Stroke::new(1.0_f32, DEPLACEMENT);
        if long < 6000.0 {
            peintre.extend(Shape::dashed_line(s, trait_, 6.0, 4.0));
        } else {
            peintre.line_segment([pos2(s[0].x, s[0].y), s[1]], trait_);
        }
    }
}

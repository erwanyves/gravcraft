//! Aperçu 2D : zone de travail, dessin importé, ou parcours relu dans le
//! G-code. Ce qui est montré du parcours est ce que la machine fera.

use crate::i18n::tr;
use crate::noyau::calques::Calque;
use crate::noyau::gcode::Trajets;
use crate::noyau::geometrie::{Point, Trajet};
use crate::noyau::programme::Programme;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Shape, Stroke};

const DEPLACEMENT: Color32 = Color32::from_rgb(0xD9, 0x82, 0x2B);
const CHOISI: Color32 = Color32::from_rgb(0xFF, 0xD5, 0x4F);
const CADRE: Color32 = Color32::from_rgb(0x2B, 0x6C, 0xB0);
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
    /// Parcours, mouvements faits (voir `Programme::avancement`),
    /// déplacements visibles.
    Parcours(&'a Parcours, f64, bool),
}

/// Encombrement du dessin, à prendre à la souris (mm).
#[derive(Clone, Copy)]
pub struct Cadre {
    pub position: Point,
    pub taille: Point,
    /// Degrés : l'angle montré et ses crans partent de là.
    pub rotation: f64,
    pub dehors: bool,
}

/// Ce que la souris demande au dessin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geste {
    /// Déplacement (mm) depuis le début du glissement.
    Deplacer(Point),
    /// Coin relâché : agrandir de ce facteur, ce point de l'encombrement fixe.
    Agrandir { ancre: Point, facteur: f64 },
    /// Poignée courbe relâchée : tourner de cet angle (degrés) autour du centre.
    Pivoter(f64),
    /// Clic en ce point ; `ajouter` : garder la sélection. `portee` : mm.
    Choisir { en: Point, portee: f64, ajouter: bool },
    /// Rectangle tracé avec Maj : ajoute ce qu'il contient.
    Entourer(Point, Point),
}

#[derive(Clone, Copy, PartialEq)]
enum Prise {
    Vue,
    Dessin,
    /// Coin tenu : (0, 0) en bas à gauche, (1, 1) en haut à droite.
    Coin(Point),
    /// Flèche courbe, à l'extérieur du même coin.
    Tour(Point),
    Rectangle,
}

const COINS: [Point; 4] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
const POIGNEE: f32 = 5.0;
/// Le cadre passe autour du dessin, pour ne pas cacher ses bords.
const MARGE: f32 = 6.0;
/// Des coins du cadre aux flèches courbes.
const TOUR: f32 = 17.0;

/// Point de l'encombrement → direction de l'écran qui s'éloigne du dessin.
fn dehors(c: Point) -> egui::Vec2 {
    vec2(2.0 * c.0 as f32 - 1.0, 1.0 - 2.0 * c.1 as f32)
}

impl Cadre {
    fn centre(&self) -> Point {
        (self.position.0 + self.taille.0 / 2.0, self.position.1 + self.taille.1 / 2.0)
    }

    /// Angle (degrés) dont la souris a tourné autour du centre, pour que
    /// l'angle FINAL du dessin tombe au dixième, ou tous les 15° (`crans`).
    fn angle(&self, de: Point, a: Point, crans: bool) -> f64 {
        let c = self.centre();
        let cap = |p: Point| (p.1 - c.1).atan2(p.0 - c.0).to_degrees();
        let brut = self.rotation + cap(a) - cap(de);
        let r = if crans { (brut / 15.0).round() * 15.0 } else { (brut * 10.0).round() / 10.0 } - self.rotation;
        (r + 180.0).rem_euclid(360.0) - 180.0
    }
}

/// Rotation tous les 15°. Ctrl et Maj restent admis : sous Linux, Alt+glisser
/// est souvent pris par le bureau pour déplacer la fenêtre.
fn crans(ui: &egui::Ui) -> bool {
    ui.input(|i| i.modifiers.alt || i.modifiers.shift || i.modifiers.command)
}

/// Facteur d'agrandissement, proportions gardées, quand le coin `c` d'un
/// encombrement `taille` est tiré de `d` (mm).
fn facteur(c: Point, taille: Point, d: Point) -> f64 {
    let v = ((2.0 * c.0 - 1.0) * taille.0, (2.0 * c.1 - 1.0) * taille.1);
    let n2 = v.0 * v.0 + v.1 * v.1;
    if n2 == 0.0 { 1.0 } else { (1.0 + (d.0 * v.0 + d.1 * v.1) / n2).max(0.01) }
}

pub struct Vue {
    /// Ce que tient le glissement en cours, et où il a commencé (écran).
    prise: Option<(Prise, Pos2)>,
    /// Point (mm) au centre, et pixels par mm.
    centre: Point,
    echelle: f32,
    /// Suit la taille de la fenêtre tant qu'on n'a ni zoomé ni déplacé.
    ajustee: bool,
    #[cfg(test)]
    cadre: Rect,
}

impl Default for Vue {
    fn default() -> Self {
        Vue { prise: None, centre: (0.0, 0.0), echelle: 1.0, ajustee: true, #[cfg(test)] cadre: Rect::ZERO }
    }
}

impl Vue {
    /// Place à l'écran d'un point en mm, telle qu'à la dernière image.
    #[cfg(test)]
    pub fn a_l_ecran(&self, p: Point) -> Pos2 {
        self.cadre.center() + vec2((p.0 - self.centre.0) as f32, (self.centre.1 - p.1) as f32) * self.echelle
    }

    pub fn ajuster(&mut self) {
        self.ajustee = true;
    }

    /// `dessin` : encombrement à déplacer ou agrandir ; None s'il est fixe.
    pub fn montrer(&mut self, ui: &mut egui::Ui, zone: (f64, f64), contenu: Contenu, dessin: Option<Cadre>, choisis: &[Trajet]) -> Option<Geste> {
        let (rep, peintre) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let cadre = rep.rect;
        #[cfg(test)]
        {
            self.cadre = cadre;
        }
        if self.ajustee {
            self.centre = (zone.0 / 2.0, zone.1 / 2.0);
            self.echelle = (cadre.width() / zone.0 as f32).min(cadre.height() / zone.1 as f32) * 0.92;
        }
        let geste = self.saisir(ui, &rep, dessin);
        if rep.dragged() && matches!(self.prise, Some((Prise::Vue, _))) && rep.drag_delta() != egui::Vec2::ZERO {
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

        // Pendant une rotation, le dessin suit la souris.
        let angle = match (self.prise, dessin, rep.hover_pos().or(rep.interact_pointer_pos())) {
            (Some((Prise::Tour(_), depart)), Some(d), Some(s)) => {
                Some((d.centre(), d.angle(self.en_mm(cadre, depart), self.en_mm(cadre, s), crans(ui))))
            }
            _ => None,
        };
        let (sin, cos) = angle.map_or(0.0, |a| a.1.to_radians()).sin_cos();
        let pivot = angle.map_or((0.0, 0.0), |a| a.0);
        let place = px;
        let px = move |p: Point| {
            let (x, y) = (p.0 - pivot.0, p.1 - pivot.1);
            place((pivot.0 + x * cos - y * sin, pivot.1 + x * sin + y * cos))
        };
        for t in choisis {
            let points: Vec<Pos2> = t.iter().map(|&p| px(p)).collect();
            peintre.add(Shape::line(points, Stroke::new(7.0_f32, CHOISI)));
        }
        match contenu {
            Contenu::Dessin(trajets, calques) => {
                for calque in calques {
                    let c = couleur(&calque.couleur).gamma_multiply(if calque.actif { 1.0 } else { 0.2 });
                    for t in trajets.get(&calque.couleur).into_iter().flatten() {
                        tracer(&peintre, cadre, t.iter().map(|&p| px(p)), c, clair(c) && calque.actif);
                    }
                }
            }
            Contenu::Parcours(p, avance, deplacements) => {
                let mut tete = None;
                for m in p.morceaux.iter().take_while(|m| (m.debut as f64) < avance) {
                    let faits = (avance - m.debut as f64).min((m.points.len() - 1) as f64);
                    let n = faits as usize;
                    // Mouvement en cours : la tête est entre deux points.
                    let en_cours = m.points.get(n + 1).filter(|_| faits.fract() > 0.0).map(|b| {
                        let (a, t) = (m.points[n], faits.fract());
                        (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
                    });
                    tete = en_cours.or(Some(m.points[n]));
                    let points = m.points[..=n].iter().copied().chain(en_cours).map(px);
                    match m.couleur {
                        Some(c) => tracer(&peintre, cadre, points, c, clair(c)),
                        None if deplacements => tirets(&peintre, cadre, points),
                        None => {}
                    }
                }
                if let Some(t) = tete.filter(|_| avance < p.mouvements as f64) {
                    peintre.circle(px(t), 5.0, TETE, Stroke::new(1.5_f32, Color32::WHITE));
                }
            }
        }
        if let Some(d) = dessin {
            self.encadrer(&peintre, &px, d, rep.hover_pos(), angle.map(|a| a.1));
        }
        let px = place;
        // Origine machine : avant gauche.
        let o = px((0.0, 0.0));
        peintre.line_segment([o, o + vec2(16.0, 0.0)], Stroke::new(2.5_f32, TETE));
        peintre.line_segment([o, o - vec2(0.0, 16.0)], Stroke::new(2.5_f32, Color32::from_rgb(0x2E, 0x7D, 0x32)));
        rep.on_hover_text_at_pointer_delayed(tr(if dessin.is_some() { "dessin_aide" } else { "zoom_aide" }));
        geste
    }

    /// Ce qui se trouve sous ce point de l'écran.
    fn sous(&self, cadre: Rect, d: &Cadre, p: Pos2) -> Prise {
        let ecran = |c: Point| {
            let (x, y) = (d.position.0 + c.0 * d.taille.0 - self.centre.0, d.position.1 + c.1 * d.taille.1 - self.centre.1);
            cadre.center() + vec2(x as f32, -y as f32) * self.echelle + dehors(c) * MARGE
        };
        let r = Rect::from_two_pos(ecran((0.0, 0.0)), ecran((1.0, 1.0)));
        // Dessin minuscule à l'écran : il se déplace, les coins le cacheraient.
        if r.width().max(r.height()) > 4.0 * POIGNEE {
            if let Some(c) = COINS.into_iter().find(|&c| ecran(c).distance(p) <= POIGNEE + 3.0) {
                return Prise::Coin(c);
            }
        }
        if let Some(c) = COINS.into_iter().find(|&c| (ecran(c) + dehors(c).normalized() * TOUR).distance(p) <= 10.0) {
            return Prise::Tour(c);
        }
        if r.contains(p) { Prise::Dessin } else { Prise::Vue }
    }

    fn saisir(&mut self, ui: &egui::Ui, rep: &egui::Response, dessin: Option<Cadre>) -> Option<Geste> {
        let maj = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        if let (true, Some(p), Some(_)) = (rep.clicked(), rep.interact_pointer_pos(), &dessin) {
            return Some(Geste::Choisir { en: self.en_mm(rep.rect, p), portee: (6.0 / self.echelle) as f64, ajouter: maj });
        }
        if rep.drag_started() {
            let depart = ui.input(|i| i.pointer.press_origin()).or(rep.interact_pointer_pos())?;
            let sous = dessin.as_ref().map(|d| self.sous(rep.rect, d, depart));
            let prise = match &dessin {
                // Avant Maj, qui sert aussi aux crans de 15°.
                Some(_) if matches!(sous, Some(Prise::Tour(_))) && rep.drag_started_by(egui::PointerButton::Primary) => sous.unwrap(),
                Some(_) if maj && rep.drag_started_by(egui::PointerButton::Primary) => Prise::Rectangle,
                Some(_) if rep.drag_started_by(egui::PointerButton::Primary) => sous.unwrap(),
                _ => Prise::Vue,
            };
            self.prise = Some((prise, depart));
        }
        let survol = match (self.prise, &dessin, rep.hover_pos()) {
            (Some((p, _)), ..) => p,
            (None, Some(d), Some(p)) => self.sous(rep.rect, d, p),
            _ => Prise::Vue,
        };
        match survol {
            Prise::Dessin => ui.ctx().set_cursor_icon(egui::CursorIcon::Move),
            Prise::Coin((x, y)) if x == y => ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNeSw),
            Prise::Coin(_) => ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe),
            Prise::Tour(_) if self.prise.is_some() => ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing),
            Prise::Tour(_) => ui.ctx().set_cursor_icon(egui::CursorIcon::Grab),
            Prise::Vue | Prise::Rectangle => {}
        }
        let (prise, depart) = self.prise?;
        let fini = !rep.dragged();
        if fini {
            self.prise = None;
        }
        // Au relâchement, la position peut manquer : la dernière connue.
        let ici = rep.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos()))?;
        if prise == Prise::Rectangle {
            return fini.then(|| Geste::Entourer(self.en_mm(rep.rect, depart), self.en_mm(rep.rect, ici)));
        }
        if let Prise::Tour(_) = prise {
            let angle = dessin?.angle(self.en_mm(rep.rect, depart), self.en_mm(rep.rect, ici), crans(ui));
            return (fini && angle != 0.0).then_some(Geste::Pivoter(angle));
        }
        let d = self.ecart(depart, ici);
        match prise {
            Prise::Dessin if dessin.is_some() => Some(Geste::Deplacer(d)),
            Prise::Coin(c) if fini => {
                let facteur = facteur(c, dessin?.taille, d);
                Some(Geste::Agrandir { ancre: (1.0 - c.0, 1.0 - c.1), facteur })
            }
            _ => None,
        }
    }

    fn en_mm(&self, cadre: Rect, p: Pos2) -> Point {
        let d = (p - cadre.center()) / self.echelle;
        (self.centre.0 + d.x as f64, self.centre.1 - d.y as f64)
    }

    /// Écart en mm, au dixième, entre deux points de l'écran.
    fn ecart(&self, de: Pos2, a: Pos2) -> Point {
        let mm = |v: f32| ((v / self.echelle) as f64 * 10.0).round() / 10.0;
        (mm(a.x - de.x), mm(de.y - a.y))
    }

    /// Pendant une rotation : l'encombrement de départ, tourné, et l'angle final.
    fn encadrer_tourne(&self, peintre: &egui::Painter, px: &impl Fn(Point) -> Pos2, d: Cadre, angle: f64, teinte: Color32) {
        let coins = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .map(|c| px((d.position.0 + c.0 * d.taille.0, d.position.1 + c.1 * d.taille.1)));
        peintre.add(Shape::closed_line(coins.to_vec(), Stroke::new(1.0_f32, teinte)));
        let centre = px(d.centre());
        peintre.circle(centre, 3.5, Color32::WHITE, Stroke::new(1.5_f32, teinte));
        // `+ 0.0` : pas de « -0 ».
        let t = format!("{} °", (((d.rotation + angle).rem_euclid(360.0) * 10.0).round() / 10.0) % 360.0 + 0.0);
        let texte = peintre.layout_no_wrap(t, egui::FontId::proportional(16.0), Color32::BLACK);
        let cadre = Rect::from_min_size(centre + vec2(10.0, 8.0), texte.size());
        peintre.rect_filled(cadre.expand(3.0), 3.0, Color32::from_white_alpha(230));
        peintre.galley(cadre.min, texte, Color32::BLACK);
    }

    /// Cadre et poignées ; pendant un agrandissement, la taille à venir.
    fn encadrer(&self, peintre: &egui::Painter, px: &impl Fn(Point) -> Pos2, d: Cadre, souris: Option<Pos2>, angle: Option<f64>) {
        let centre = px(d.centre());
        let mut d = d;
        let mut etiquette = None;
        if let (Some((Prise::Coin(c), depart)), Some(s)) = (self.prise, souris) {
            let f = facteur(c, d.taille, self.ecart(depart, s));
            let taille = (d.taille.0 * f, d.taille.1 * f);
            let fixe = (1.0 - c.0, 1.0 - c.1);
            d.position = (d.position.0 + fixe.0 * (d.taille.0 - taille.0), d.position.1 + fixe.1 * (d.taille.1 - taille.1));
            d.taille = taille;
            etiquette = Some(format!("{:.1} × {:.1} mm", taille.0, taille.1));
        }
        if let (Some((Prise::Rectangle, depart)), Some(s)) = (self.prise, souris) {
            peintre.rect(Rect::from_two_pos(depart, s), 0.0, CHOISI.gamma_multiply(0.25), Stroke::new(1.0_f32, CADRE), egui::StrokeKind::Middle);
        }
        let teinte = if d.dehors { TETE } else { CADRE };
        if let Some(a) = angle {
            self.encadrer_tourne(peintre, px, d, a, teinte);
            return;
        }
        let r = Rect::from_two_pos(px(d.position), px((d.position.0 + d.taille.0, d.position.1 + d.taille.1))).expand(MARGE);
        peintre.rect_stroke(r, 0.0, Stroke::new(1.0_f32, teinte), egui::StrokeKind::Middle);
        for p in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()] {
            let c = Rect::from_center_size(p, egui::Vec2::splat(2.0 * POIGNEE - 2.0));
            peintre.rect(c, 1.0, Color32::WHITE, Stroke::new(1.5_f32, teinte), egui::StrokeKind::Middle);
        }
        if etiquette.is_none() {
            for (c, p) in COINS.into_iter().zip([r.left_bottom(), r.right_bottom(), r.left_top(), r.right_top()]) {
                fleche_courbe(peintre, p, dehors(c).angle(), teinte);
            }
            peintre.circle_stroke(centre, 3.5, Stroke::new(1.5_f32, teinte));
        }
        if let Some(t) = etiquette {
            peintre.text(r.center_top() - vec2(0.0, 6.0), egui::Align2::CENTER_BOTTOM, t, egui::FontId::proportional(14.0), Color32::BLACK);
        }
    }
}

/// Arc à deux pointes autour d'un coin du cadre, tourné vers `cap`.
fn fleche_courbe(peintre: &egui::Painter, coin: Pos2, cap: f32, teinte: Color32) {
    let sur_arc = |a: f32, rayon: f32| coin + egui::Vec2::angled(cap + a) * rayon;
    let arc: Vec<Pos2> = (-8..=8).map(|i| sur_arc(i as f32 * 0.075, TOUR)).collect();
    // Liseré blanc : lisible sur les traits et sur le fond gris.
    peintre.add(Shape::line(arc.clone(), Stroke::new(5.0_f32, Color32::WHITE)));
    peintre.add(Shape::line(arc, Stroke::new(2.2_f32, teinte)));
    for sens in [-1.0, 1.0] {
        let pointe = vec![sur_arc(sens * 0.95, TOUR), sur_arc(sens * 0.55, TOUR + 5.0), sur_arc(sens * 0.55, TOUR - 5.0)];
        peintre.add(Shape::convex_polygon(pointe, teinte, Stroke::new(1.0_f32, Color32::WHITE)));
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

//! Lire un SVG ou un DXF en polylignes par couleur, en millimètres, axe Y vers
//! le haut. Tout ce qui est écarté ou supposé est dit dans `messages`.

mod aci;
mod dxf;
mod svg;

use crate::noyau::geometrie::{Point, Trajet};
use crate::noyau::Message;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default)]
pub struct Importe {
    /// (couleur `#RRGGBB`, polylignes), dans l'ordre du fichier.
    pub traces: Vec<(String, Vec<Trajet>)>,
    /// Numéro de chaque polyligne de `traces`. Il compte aussi les polylignes
    /// écartées, et reste donc le même à toutes les échelles.
    pub numeros: Vec<Vec<usize>>,
    lues: usize,
    pub messages: Vec<Message>,
    /// DXF qui ne déclare pas son unité : `unite_mm` a servi.
    pub sans_unite: bool,
}

pub const EXTENSIONS: [&str; 3] = ["svg", "svgz", "dxf"];

pub fn extension(chemin: &Path) -> Option<&'static str> {
    let e = chemin.extension()?.to_str()?.to_lowercase();
    EXTENSIONS.into_iter().find(|x| *x == e)
}

/// Lit le fichier du disque.
pub fn importer(chemin: &Path, tolerance: f64, unite_mm: f64) -> Result<Importe, Message> {
    importer_octets(chemin, &lire_octets(chemin)?, tolerance, unite_mm)
}

fn nom(chemin: &Path) -> String {
    chemin.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn illisible(chemin: &Path, erreur: String) -> Message {
    Message::new("import_illisible").avec("fichier", nom(chemin)).avec("erreur", erreur)
}

pub fn lire_octets(chemin: &Path) -> Result<Vec<u8>, Message> {
    if extension(chemin).is_none() {
        return Err(Message::new("import_format").avec("fichier", nom(chemin)));
    }
    std::fs::read(chemin).map_err(|e| illisible(chemin, e.to_string()))
}

/// Contenu déjà lu ; `chemin` ne donne que le nom et le format.
/// `tolerance` : écart maximal (mm) entre une courbe et ses segments.
/// `unite_mm` : valeur en mm d'une unité, pour un DXF qui ne la déclare pas.
pub fn importer_octets(chemin: &Path, octets: &[u8], tolerance: f64, unite_mm: f64) -> Result<Importe, Message> {
    let Some(genre) = extension(chemin) else {
        return Err(Message::new("import_format").avec("fichier", nom(chemin)));
    };
    let mut r = match genre {
        "dxf" => dxf::lire(octets, tolerance, unite_mm),
        _ => svg::lire(octets, tolerance),
    }
    .map_err(|e| match e {
        Erreur::Texte(t) => illisible(chemin, t),
        Erreur::Message(m) => m.avec("fichier", nom(chemin)),
    })?;
    if r.traces.is_empty() {
        r.messages.push(Message::new("import_vide"));
    }
    Ok(r)
}

enum Erreur {
    Texte(String),
    Message(Message),
}

impl From<String> for Erreur {
    fn from(t: String) -> Self {
        Erreur::Texte(t)
    }
}

/// Courbe `point(t)`, t de 0 à 1 → points, départ compris. Un intervalle est
/// gardé quand ses points au quart, au milieu et aux trois quarts sont assez
/// près de la corde ; `parts` intervalles au départ, pour ne manquer ni une
/// inflexion ni un tour complet.
fn aplatir(point: impl Fn(f64) -> Point, tolerance: f64, parts: usize) -> Trajet {
    fn ecart(p: Point, a: Point, b: Point) -> f64 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n2 = dx * dx + dy * dy;
        let t = if n2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / n2).clamp(0.0, 1.0) };
        (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
    }
    fn decouper(f: &dyn Fn(f64) -> Point, tol: f64, a: (f64, Point), b: (f64, Point), niveau: u32, r: &mut Trajet) {
        let tm = (a.0 + b.0) / 2.0;
        let m = f(tm);
        let sondes = [f((a.0 + tm) / 2.0), m, f((tm + b.0) / 2.0)];
        if niveau >= 14 || sondes.iter().all(|&q| ecart(q, a.1, b.1) <= tol) {
            r.push(b.1);
        } else {
            decouper(f, tol, a, (tm, m), niveau + 1, r);
            decouper(f, tol, (tm, m), b, niveau + 1, r);
        }
    }
    // Les sondes ne tombent pas toujours sur l'écart maximal : marge.
    let tol = 0.9 * tolerance;
    let mut a = (0.0, point(0.0));
    let mut r = vec![a.1];
    for i in 1..=parts {
        let t = i as f64 / parts as f64;
        let b = (t, point(t));
        decouper(&point, tol, a, b, 0, &mut r);
        a = b;
    }
    r
}

/// Ajoute des polylignes sans points répétés. Coordonnées au dix-millième de
/// mm : usvg calcule en simple précision, et 400,00003 mm sortirait d'une
/// zone de 400.
fn ajouter(r: &mut Importe, couleur: String, polylignes: Vec<Trajet>) -> Result<(), Erreur> {
    let (mut propres, mut numeros) = (Vec::new(), Vec::new());
    for pl in polylignes {
        r.lues += 1;
        let mut nette: Trajet = pl.iter().map(|p| ((p.0 * 1e4).round() / 1e4, (p.1 * 1e4).round() / 1e4)).collect();
        if nette.iter().any(|p| !(p.0.is_finite() && p.1.is_finite() && p.0.abs() < 1e9 && p.1.abs() < 1e9)) {
            return Err(Erreur::Message(Message::new("import_non_fini")));
        }
        nette.dedup();
        if nette.len() >= 2 {
            propres.push(nette);
            numeros.push(r.lues - 1);
        }
    }
    if !propres.is_empty() {
        r.traces.push((couleur, propres));
        r.numeros.push(numeros);
    }
    Ok(())
}

/// « TEXT × 3, HATCH × 1 »
fn details(comptes: &BTreeMap<String, usize>) -> String {
    comptes.iter().map(|(n, k)| format!("{n} × {k}")).collect::<Vec<_>>().join(", ")
}

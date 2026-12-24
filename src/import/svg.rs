//! SVG, lu par usvg (styles CSS, `use`, transformations, unités résolus).

use super::{ajouter, aplatir, Erreur, Importe};
use crate::noyau::geometrie::Trajet;
use crate::noyau::Message;
use std::cell::RefCell;
use usvg::tiny_skia_path::{PathSegment, Point as P};
use usvg::{Group, Node, Paint, Transform, Tree};

const MM_PAR_PX: f64 = 25.4 / 96.0; // CSS : 96 px par pouce

/// Taille déclarée en unité réelle, en mm ; None pour px, % ou absente.
fn taille_mm(texte: Option<&str>) -> Option<f64> {
    let t = texte?.trim();
    [("mm", 1.0), ("cm", 10.0), ("in", 25.4), ("pt", 25.4 / 72.0), ("pc", 25.4 / 6.0)]
        .into_iter()
        .find_map(|(u, k)| Some(t.strip_suffix(u)?.trim().parse::<f64>().ok()? * k))
}

pub fn lire(octets: &[u8], tolerance: f64) -> Result<Importe, Erreur> {
    let decompresse;
    let octets = if octets.starts_with(&[0x1f, 0x8b]) {
        decompresse = usvg::decompress_svgz(octets).map_err(|e| e.to_string())?;
        &decompresse
    } else {
        octets
    };
    let texte = std::str::from_utf8(octets).map_err(|e| e.to_string())?;
    let options = usvg::roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let xml = usvg::roxmltree::Document::parse_with_options(texte, options).map_err(|e| e.to_string())?;
    let racine = xml.root_element();
    if racine.tag_name().name() != "svg" {
        return Err(Erreur::Message(Message::new("import_pas_svg")));
    }

    let mut r = Importe::default();
    let tailles = [taille_mm(racine.attribute("width")), taille_mm(racine.attribute("height"))];
    if tailles.contains(&None) {
        r.messages.push(Message::new("svg_sans_unite"));
    }
    // usvg n'expose ses avertissements (tracé mal formé…) que par `log`.
    AVIS.with_borrow_mut(Vec::clear);
    let _ = log::set_logger(&JOURNAL).map(|()| log::set_max_level(log::LevelFilter::Warn));
    // Images : comptées plus bas, jamais chargées (ni lues sur le disque).
    let sans_images = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let arbre = Tree::from_xmltree(&xml, &usvg::Options::default(), &sans_images)
        .map_err(|e| e.to_string())?;
    let avis = AVIS.with_borrow_mut(std::mem::take);
    if let Some(premier) = avis.first() {
        r.messages.push(Message::new("svg_partiel").avec("erreur", premier));
    }

    // Recalage sur la taille déclarée : usvg travaille en simple précision.
    let echelle = match tailles[0] {
        Some(l) if ((l / arbre.size().width() as f64) / MM_PAR_PX - 1.0).abs() < 1e-3 => {
            l / arbre.size().width() as f64
        }
        _ => MM_PAR_PX,
    };
    let mut lecteur = Lecteur {
        echelle,
        bas: arbre.size().height() as f64 * echelle,
        tolerance,
        invisibles: 0,
        decoupes: 0,
        r,
    };
    lecteur.groupe(arbre.root())?;
    let Lecteur { invisibles, decoupes, mut r, .. } = lecteur;

    // Comptés dans le fichier : usvg retire les textes, et une image liée
    // introuvable disparaîtrait sans un mot.
    let compter = |noms: &[&str]| xml.descendants().filter(|n| n.is_element() && noms.contains(&n.tag_name().name())).count();
    for (cle, nombre) in [
        ("svg_texte", compter(&["text", "foreignObject"])),
        ("svg_image", compter(&["image"])),
        ("svg_invisible", invisibles),
        ("svg_decoupe", decoupes),
    ] {
        if nombre > 0 {
            r.messages.push(Message::new(cle).avec("nombre", nombre));
        }
    }
    Ok(r)
}

struct Lecteur {
    echelle: f64,
    /// Y descend en SVG : on le retourne autour du bas de la page.
    bas: f64,
    tolerance: f64,
    invisibles: usize,
    decoupes: usize,
    r: Importe,
}

impl Lecteur {
    fn groupe(&mut self, g: &Group) -> Result<(), Erreur> {
        if g.clip_path().is_some() || g.mask().is_some() {
            self.decoupes += 1;
        }
        for noeud in g.children() {
            match noeud {
                Node::Group(g) => self.groupe(g)?,
                Node::Path(p) => {
                    // Le trait donne la couleur ; à défaut, le remplissage.
                    let trait_ = p.stroke().filter(|s| s.opacity().get() > 0.0).map(|s| s.paint());
                    let fond = p.fill().filter(|f| f.opacity().get() > 0.0).map(|f| f.paint());
                    match trait_.or(fond).filter(|_| p.is_visible()) {
                        Some(peinture) => {
                            let couleur = match peinture {
                                Paint::Color(c) => format!("#{:02X}{:02X}{:02X}", c.red, c.green, c.blue),
                                _ => "#000000".into(), // dégradé ou motif : pas de teinte
                            };
                            let pls = self.polylignes(p.data().segments(), p.abs_transform());
                            ajouter(&mut self.r, couleur, pls)?;
                        }
                        None => self.invisibles += 1,
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn polylignes(&self, segments: impl Iterator<Item = PathSegment>, t: Transform) -> Vec<Trajet> {
        let mm = |p: P| {
            let (x, y) = (p.x as f64, p.y as f64);
            let (a, b, c, d) = (t.sx as f64, t.ky as f64, t.kx as f64, t.sy as f64);
            (
                (a * x + c * y + t.tx as f64) * self.echelle,
                self.bas - (b * x + d * y + t.ty as f64) * self.echelle,
            )
        };
        let mut r: Vec<Trajet> = Vec::new();
        let courbe = |poles: &[P], r: &mut Vec<Trajet>| {
            let poles: Vec<_> = poles.iter().map(|&p| mm(p)).collect();
            let Some(courante) = r.last_mut() else { return };
            let depart = courante[courante.len() - 1];
            // De Casteljau : exact et stable aux deux bouts.
            let point = |t: f64| {
                let mut q = [depart, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)];
                q[1..=poles.len()].copy_from_slice(&poles);
                for n in (1..=poles.len()).rev() {
                    for i in 0..n {
                        q[i] = (q[i].0 + t * (q[i + 1].0 - q[i].0), q[i].1 + t * (q[i + 1].1 - q[i].1));
                    }
                }
                q[0]
            };
            courante.extend(&aplatir(point, self.tolerance, 4)[1..]);
        };
        for s in segments {
            match s {
                PathSegment::MoveTo(p) => r.push(vec![mm(p)]),
                PathSegment::LineTo(p) => {
                    if let Some(c) = r.last_mut() {
                        c.push(mm(p));
                    }
                }
                PathSegment::QuadTo(a, b) => courbe(&[a, b], &mut r),
                PathSegment::CubicTo(a, b, c) => courbe(&[a, b, c], &mut r),
                PathSegment::Close => {
                    if let Some(c) = r.last_mut() {
                        let depart = c[0];
                        c.push(depart);
                        // Un tracé qui continue après Z repart de là.
                        r.push(vec![depart]);
                    }
                }
            }
        }
        r
    }
}

thread_local!(static AVIS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

struct Journal;
static JOURNAL: Journal = Journal;

impl log::Log for Journal {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn && m.target().starts_with("usvg")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            AVIS.with_borrow_mut(|a| a.push(record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

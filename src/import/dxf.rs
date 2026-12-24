//! DXF ASCII, lu directement : paires « code, valeur ».
//!
//! Lecteur écrit pour GravCraft : la bibliothèque `dxf` s'arrête sans rien
//! dire à la première entité qu'elle ne comprend pas, et le dessin serait
//! tronqué en silence. Ici, tout ce qui n'est pas gravé est compté par type.

use super::{aci::ACI, ajouter, aplatir, details, Erreur, Importe};
use crate::noyau::geometrie::Trajet;
use crate::noyau::Message;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::TAU;

/// Écart de hauteur (mm) toléré : au-delà, l'élément n'est pas parallèle à XY.
const TOLERANCE_PLAN: f64 = 0.001;
const NIVEAUX_MAX: usize = 32;

type P3 = [f64; 3];

/// `$INSUNITS` → mm.
fn unite(code: i64) -> Option<f64> {
    Some(match code {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        4 => 1.0,
        5 => 10.0,
        6 => 1000.0,
        7 => 1e6,
        8 => 25.4e-6,
        9 => 0.0254,
        10 => 914.4,
        12 => 1e-6,
        13 => 1e-3,
        14 => 100.0,
        15 => 1e4,
        16 => 1e5,
        21 => 1200.0 / 3937.0 * 1000.0,
        _ => return None,
    })
}

/// Entité brute : type et paires, dans l'ordre du fichier.
#[derive(Debug, Default)]
struct Entite {
    genre: String,
    paires: Vec<(i32, String)>,
    /// Sommets d'une POLYLINE.
    enfants: Vec<Entite>,
}

fn reel(texte: &str) -> Result<f64, Erreur> {
    texte.trim().parse().map_err(|_| Erreur::Texte(format!("nombre invalide : {texte:?}")))
}

impl Entite {
    fn texte(&self, code: i32) -> Option<&str> {
        self.paires.iter().find(|p| p.0 == code).map(|p| p.1.trim())
    }
    fn reel(&self, code: i32, defaut: f64) -> Result<f64, Erreur> {
        self.texte(code).map_or(Ok(defaut), reel)
    }
    fn entier(&self, code: i32, defaut: i64) -> Result<i64, Erreur> {
        Ok(self.reel(code, defaut as f64)? as i64)
    }
    fn point(&self, code: i32, defaut: P3) -> Result<P3, Erreur> {
        Ok([
            self.reel(code, defaut[0])?,
            self.reel(code + 10, defaut[1])?,
            self.reel(code + 20, defaut[2])?,
        ])
    }
    /// Points répétés : chaque `code` en commence un.
    fn points(&self, code: i32) -> Result<Vec<P3>, Erreur> {
        let mut r: Vec<P3> = Vec::new();
        for (c, v) in &self.paires {
            if *c == code {
                r.push([reel(v)?, 0.0, 0.0]);
            } else if let Some(p) = r.last_mut() {
                if *c == code + 10 {
                    p[1] = reel(v)?;
                } else if *c == code + 20 {
                    p[2] = reel(v)?;
                }
            }
        }
        Ok(r)
    }
    fn reels(&self, code: i32) -> Result<Vec<f64>, Erreur> {
        self.paires.iter().filter(|p| p.0 == code).map(|p| reel(&p.1)).collect()
    }
}

// ------------------------------------------------------------ transformations
/// Affine : image des axes, puis translation.
#[derive(Clone, Copy)]
struct Repere {
    axes: [P3; 3],
    o: P3,
}

impl Repere {
    const IDENTITE: Repere = Repere { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], o: [0.0; 3] };

    fn vecteur(&self, v: P3) -> P3 {
        [0, 1, 2].map(|i| (0..3).map(|k| self.axes[k][i] * v[k]).sum())
    }
    fn point(&self, p: P3) -> P3 {
        let v = self.vecteur(p);
        [0, 1, 2].map(|i| v[i] + self.o[i])
    }
    /// `self` après `b`.
    fn apres(&self, b: &Repere) -> Repere {
        Repere { axes: b.axes.map(|a| self.vecteur(a)), o: self.point(b.o) }
    }
    /// Repère de l'entité (« axe arbitraire » du format DXF, code 210).
    fn extrusion(e: &Entite) -> Result<Repere, Erreur> {
        let n = e.point(210, [0.0, 0.0, 1.0])?;
        let long = norme(n);
        if long == 0.0 || n == [0.0, 0.0, 1.0] {
            return Ok(Repere::IDENTITE);
        }
        let z = n.map(|c| c / long);
        let guide = if z[0].abs() < 1.0 / 64.0 && z[1].abs() < 1.0 / 64.0 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
        let x = vectoriel(guide, z);
        let lx = norme(x);
        let x = x.map(|c| c / lx);
        Ok(Repere { axes: [x, vectoriel(z, x), z], o: [0.0; 3] })
    }
}

fn norme(v: P3) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
fn vectoriel(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

// -------------------------------------------------------------------- lecture
struct Calque {
    couleur: String,
    masque: bool,
}

struct Bloc {
    base: P3,
    externe: bool,
    entites: Vec<Entite>,
}

fn aci(code: i64) -> String {
    match code.abs() {
        // 7 : « noir ou blanc » selon le fond.
        c @ (1..=6 | 8..=255) => format!("#{:06X}", ACI[c as usize - 1]),
        _ => "#000000".into(),
    }
}

pub fn lire(octets: &[u8], tolerance: f64, unite_mm: f64) -> Result<Importe, Erreur> {
    if octets.starts_with(b"AutoCAD Binary DXF") {
        return Err(Erreur::Message(Message::new("dxf_binaire")));
    }
    // Les vieux DXF ne sont pas en UTF-8 ; seuls des noms en dépendent.
    let texte = match std::str::from_utf8(octets) {
        Ok(t) => t.to_string(),
        Err(_) => octets.iter().map(|&o| o as char).collect(),
    };
    let texte = texte.trim_start_matches('\u{feff}');
    let mut lignes = texte.lines();
    let mut paires: Vec<(i32, String)> = Vec::new();
    let mut fini = false;
    while let (Some(code), Some(valeur)) = (lignes.next(), lignes.next()) {
        let code: i32 = code
            .trim()
            .parse()
            .map_err(|_| Erreur::Texte(format!("code DXF invalide à la ligne {}", 2 * paires.len() + 1)))?;
        if code == 0 && valeur.trim() == "EOF" {
            fini = true;
            break;
        }
        paires.push((code, valeur.to_string()));
    }
    let mut r = Importe::default();
    if !paires.iter().any(|(c, v)| *c == 0 && v.trim() == "SECTION") {
        return Err(Erreur::Texte("aucune section DXF".into()));
    }
    if !fini {
        r.messages.push(Message::new("dxf_tronque"));
    }

    let mut f = Lecteur {
        tolerance,
        facteur: 1.0,
        calques: HashMap::new(),
        blocs: HashMap::new(),
        ecartes: BTreeMap::new(),
        masques: BTreeSet::new(),
        nombre_masques: 0,
        non_plans: 0,
        r,
    };
    let mut insunits = 0;
    let mut modele = Vec::new();
    // Une entrée par paire de code 0 : SECTION, TABLE, LAYER, LINE…
    let mut section = String::new();
    let mut bloc: Option<(String, Bloc)> = None;
    let mut i = 0;
    while i < paires.len() {
        if paires[i].0 != 0 {
            i += 1;
            continue;
        }
        let fin = (i + 1..paires.len()).find(|&k| paires[k].0 == 0).unwrap_or(paires.len());
        let e = Entite {
            genre: paires[i].1.trim().to_uppercase(),
            // Données d'extension (1000 et plus) : hors géométrie.
            paires: paires[i + 1..fin].iter().take_while(|p| p.0 < 1000).cloned().collect(),
            enfants: vec![],
        };
        i = fin;
        match (e.genre.as_str(), section.as_str()) {
            ("SECTION", _) => {
                section = e.texte(2).unwrap_or("").to_uppercase();
                if section == "HEADER" {
                    if let Some(k) = e.paires.iter().position(|p| p.0 == 9 && p.1.trim() == "$INSUNITS") {
                        if let Some((70, v)) = e.paires.get(k + 1) {
                            insunits = reel(v)? as i64;
                        }
                    }
                }
            }
            ("ENDSEC", _) => section.clear(),
            ("LAYER", "TABLES") => {
                let code = e.entier(62, 7)?;
                let couleur = match e.texte(420) {
                    Some(v) => format!("#{:06X}", reel(v)? as u32 & 0xFF_FFFF),
                    None => aci(code),
                };
                let masque = code < 0 || e.entier(70, 0)? & 1 != 0;
                f.calques.insert(e.texte(2).unwrap_or("").to_lowercase(), Calque { couleur, masque });
            }
            ("BLOCK", "BLOCKS") => {
                let nom = e.texte(2).unwrap_or("").to_lowercase();
                // 4 : référence externe ; 8 : sa variante superposée.
                let externe = e.entier(70, 0)? & (4 | 8) != 0;
                bloc = Some((nom, Bloc { base: e.point(10, [0.0; 3])?, externe, entites: vec![] }));
            }
            ("ENDBLK", _) => {
                if let Some((nom, b)) = bloc.take() {
                    f.blocs.insert(nom, b);
                }
            }
            (_, "BLOCKS" | "ENTITIES") => {
                let liste = match &mut bloc {
                    Some((_, b)) => &mut b.entites,
                    None => &mut modele,
                };
                match e.genre.as_str() {
                    "SEQEND" => {}
                    "VERTEX" => match liste.last_mut() {
                        Some(p) if p.genre == "POLYLINE" => p.enfants.push(e),
                        _ => return Err(Erreur::Texte("VERTEX hors d'une POLYLINE".into())),
                    },
                    _ => liste.push(e),
                }
            }
            _ => {}
        }
    }

    f.r.sans_unite = insunits == 0;
    f.facteur = if insunits == 0 {
        f.r.messages.push(Message::new("dxf_sans_unite").mm("facteur", unite_mm));
        unite_mm
    } else {
        unite(insunits)
            .ok_or_else(|| Erreur::Message(Message::new("dxf_unite_inconnue").avec("code", insunits)))?
    };

    let blocs = std::mem::take(&mut f.blocs);
    let contexte = Contexte { repere: Repere::IDENTITE, calque: None, couleur: "#000000".into(), niveau: 0 };
    f.parcourir(&modele, &blocs, &contexte)?;
    let mut r = f.r;
    if !f.ecartes.is_empty() {
        r.messages.push(Message::new("dxf_ecartes").avec("details", details(&f.ecartes)));
    }
    if f.nombre_masques > 0 {
        let noms = f.masques.into_iter().collect::<Vec<_>>().join(", ");
        r.messages.push(Message::new("dxf_masques").avec("calques", noms).avec("nombre", f.nombre_masques));
    }
    if f.non_plans > 0 {
        r.messages.push(Message::new("dxf_non_plans").avec("nombre", f.non_plans));
    }
    Ok(r)
}

/// Ce qu'une insertion de bloc transmet à son contenu.
struct Contexte {
    repere: Repere,
    calque: Option<String>,
    couleur: String,
    niveau: usize,
}

struct Lecteur {
    tolerance: f64,
    facteur: f64,
    calques: HashMap<String, Calque>,
    blocs: HashMap<String, Bloc>,
    ecartes: BTreeMap<String, usize>,
    masques: BTreeSet<String>,
    nombre_masques: usize,
    non_plans: usize,
    r: Importe,
}

impl Lecteur {
    fn couleur(&self, e: &Entite, calque: &str, ctx: &Contexte) -> Result<String, Erreur> {
        if let Some(v) = e.texte(420) {
            return Ok(format!("#{:06X}", reel(v)? as u32 & 0xFF_FFFF));
        }
        Ok(match e.entier(62, 256)? {
            0 => ctx.couleur.clone(),
            256 => self.calques.get(&calque.to_lowercase()).map_or("#000000".into(), |c| c.couleur.clone()),
            code => aci(code),
        })
    }

    fn parcourir(&mut self, entites: &[Entite], blocs: &HashMap<String, Bloc>, ctx: &Contexte) -> Result<(), Erreur> {
        for e in entites {
            if e.entier(67, 0)? == 1 {
                continue; // espace papier : la mise en page, pas le dessin
            }
            // Dans un bloc, le calque « 0 » est celui de l'insertion.
            let calque = match (e.texte(8).unwrap_or("0"), &ctx.calque) {
                ("0", Some(herite)) => herite.clone(),
                (nom, _) => nom.to_string(),
            };
            if e.entier(60, 0)? == 1 || self.calques.get(&calque.to_lowercase()).is_some_and(|c| c.masque) {
                self.masques.insert(calque);
                self.nombre_masques += 1;
                continue;
            }
            let couleur = self.couleur(e, &calque, ctx)?;
            if e.genre == "INSERT" {
                self.insertion(e, blocs, ctx, calque, couleur)?;
                continue;
            }
            let Some(courbes) = self.courbes(e, &ctx.repere)? else {
                *self.ecartes.entry(e.genre.clone()).or_default() += 1;
                continue;
            };
            let zs = || courbes.iter().flat_map(|c| &c.1);
            let (bas, haut) = zs().fold((f64::INFINITY, f64::NEG_INFINITY), |(b, h), &z| (b.min(z), h.max(z)));
            if haut - bas > TOLERANCE_PLAN {
                self.non_plans += 1;
                continue;
            }
            ajouter(&mut self.r, couleur, courbes.into_iter().map(|c| c.0).collect())?;
        }
        Ok(())
    }

    fn insertion(&mut self, e: &Entite, blocs: &HashMap<String, Bloc>, ctx: &Contexte, calque: String, couleur: String) -> Result<(), Erreur> {
        let bloc = blocs.get(&e.texte(2).unwrap_or("").to_lowercase()).filter(|b| !b.externe);
        let Some(bloc) = bloc.filter(|_| ctx.niveau < NIVEAUX_MAX) else {
            *self.ecartes.entry("INSERT".into()).or_default() += 1;
            return Ok(());
        };
        let place = e.point(10, [0.0; 3])?;
        let k = [e.reel(41, 1.0)?, e.reel(42, 1.0)?, e.reel(43, 1.0)?];
        let (sin, cos) = e.reel(50, 0.0)?.to_radians().sin_cos();
        let tour = Repere { axes: [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]], o: [0.0; 3] };
        let forme = Repere {
            axes: [[k[0], 0.0, 0.0], [0.0, k[1], 0.0], [0.0, 0.0, k[2]]],
            o: [0, 1, 2].map(|i| -bloc.base[i] * k[i]),
        };
        let parent = ctx.repere.apres(&Repere::extrusion(e)?);
        let (colonnes, rangees) = (e.entier(70, 1)?.max(1), e.entier(71, 1)?.max(1));
        let (dx, dy) = (e.reel(44, 0.0)?, e.reel(45, 0.0)?);
        if colonnes.saturating_mul(rangees) > 100_000 {
            return Err(Erreur::Texte(format!("INSERT répété {colonnes} × {rangees} fois")));
        }
        for j in 0..rangees {
            for i in 0..colonnes {
                let pas = tour.vecteur([i as f64 * dx, j as f64 * dy, 0.0]);
                let pose = Repere { o: [0, 1, 2].map(|n| place[n] + pas[n]), ..tour };
                let interieur = Contexte {
                    repere: parent.apres(&pose).apres(&forme),
                    calque: Some(calque.clone()),
                    couleur: couleur.clone(),
                    niveau: ctx.niveau + 1,
                };
                self.parcourir(&bloc.entites, blocs, &interieur)?;
            }
        }
        Ok(())
    }

    /// Polylignes (mm) et hauteurs d'une entité ; None si elle ne se grave pas.
    #[allow(clippy::type_complexity)]
    fn courbes(&self, e: &Entite, repere: &Repere) -> Result<Option<Vec<(Trajet, Vec<f64>)>>, Erreur> {
        let objet = repere.apres(&Repere::extrusion(e)?);
        let mm = |p: P3| p.map(|c| c * self.facteur);
        let courbe = |f: &dyn Fn(f64) -> P3, parts: usize| {
            let plan = |t| {
                let p = f(t);
                (p[0], p[1])
            };
            let zs = (0..=32).map(|i| f(i as f64 / 32.0)[2]).collect();
            (aplatir(plan, self.tolerance, parts), zs)
        };
        // Arc d'ellipse : centre + a cos t + b sin t. Huit parts par tour.
        let arc = |r: &Repere, c: P3, a: P3, b: P3, t0: f64, balayage: f64| {
            let (c, a, b) = (mm(r.point(c)), mm(r.vecteur(a)), mm(r.vecteur(b)));
            let parts = (balayage.abs() / TAU * 8.0).ceil().max(1.0) as usize;
            let point = move |t: f64| {
                let (sin, cos) = (t0 + t * balayage).sin_cos();
                [0, 1, 2].map(|i| c[i] + a[i] * cos + b[i] * sin)
            };
            let mut r = courbe(&point, parts);
            if (balayage.abs() - TAU).abs() < 1e-9 {
                let n = r.0.len();
                r.0[n - 1] = r.0[0];
            }
            r
        };
        let tour = |debut: f64, fin: f64| {
            let b = (fin - debut).rem_euclid(TAU);
            if b < 1e-9 { TAU } else { b }
        };

        Ok(Some(match e.genre.as_str() {
            "LINE" => {
                let p = [mm(repere.point(e.point(10, [0.0; 3])?)), mm(repere.point(e.point(11, [0.0; 3])?))];
                vec![(p.iter().map(|p| (p[0], p[1])).collect(), p.iter().map(|p| p[2]).collect())]
            }
            "CIRCLE" | "ARC" => {
                let r = e.reel(40, 0.0)?;
                let (t0, balayage) = if e.genre == "ARC" {
                    let (a, b) = (e.reel(50, 0.0)?.to_radians(), e.reel(51, 360.0)?.to_radians());
                    (a, tour(a, b))
                } else {
                    (0.0, TAU)
                };
                vec![arc(&objet, e.point(10, [0.0; 3])?, [r, 0.0, 0.0], [0.0, r, 0.0], t0, balayage)]
            }
            "ELLIPSE" => {
                // Centre et grand axe sont donnés dans le repère du dessin.
                let grand = e.point(11, [1.0, 0.0, 0.0])?;
                let n = e.point(210, [0.0, 0.0, 1.0])?;
                let ratio = e.reel(40, 1.0)? / norme(n).max(1e-12);
                let petit = vectoriel(n, grand).map(|c| c * ratio);
                let (a, b) = (e.reel(41, 0.0)?, e.reel(42, TAU)?);
                vec![arc(repere, e.point(10, [0.0; 3])?, grand, petit, a, tour(a, b))]
            }
            "LWPOLYLINE" => {
                let z = e.reel(38, 0.0)?;
                let mut s: Vec<(P3, f64)> = Vec::new();
                for (c, v) in &e.paires {
                    match (*c, s.last_mut()) {
                        (10, _) => s.push(([reel(v)?, 0.0, z], 0.0)),
                        (20, Some(p)) => p.0[1] = reel(v)?,
                        (42, Some(p)) => p.1 = reel(v)?,
                        _ => {}
                    }
                }
                vec![self.polyligne(&s, e.entier(70, 0)? & 1 != 0, &objet)]
            }
            "POLYLINE" => {
                let drapeaux = e.entier(70, 0)?;
                if drapeaux & (16 | 64) != 0 {
                    return Ok(None); // maillage
                }
                let mut s = Vec::new();
                for v in &e.enfants {
                    if v.entier(70, 0)? & 16 == 0 {
                        // 16 : point de contrôle, hors du tracé.
                        s.push((v.point(10, [0.0; 3])?, v.reel(42, 0.0)?));
                    }
                }
                let en_3d = drapeaux & 8 != 0;
                if en_3d {
                    s.iter_mut().for_each(|p| p.1 = 0.0);
                } else {
                    let z = e.reel(30, 0.0)?;
                    s.iter_mut().for_each(|p| p.0[2] = z);
                }
                vec![self.polyligne(&s, drapeaux & 1 != 0, if en_3d { repere } else { &objet })]
            }
            "SPLINE" => {
                let degre = e.entier(71, 3)?.clamp(0, 25) as usize;
                let (noeuds, poles) = (e.reels(40)?, e.points(10)?);
                let mut poids = e.reels(41)?;
                if poids.len() != poles.len() {
                    poids = vec![1.0; poles.len()];
                }
                let n = poles.len();
                // Définie par ses seuls points de passage : non prise en charge.
                if degre == 0 || n <= degre || noeuds.len() != n + degre + 1 || noeuds.windows(2).any(|w| w[1] < w[0]) {
                    return Ok(None);
                }
                let poles: Vec<P3> = poles.iter().map(|&p| mm(repere.point(p))).collect();
                let mut points: Trajet = Vec::new();
                let mut zs = Vec::new();
                for k in degre..n {
                    let (a, b) = (noeuds[k], noeuds[k + 1]);
                    if b <= a {
                        continue;
                    }
                    let (pl, z) = courbe(&|t| de_boor(degre, k, a + t * (b - a), &noeuds, &poles, &poids), 4);
                    points.extend(&pl[usize::from(!points.is_empty())..]);
                    zs.extend(z);
                }
                vec![(points, zs)]
            }
            _ => return Ok(None),
        }))
    }

    /// Sommets et renflements (tangente du quart de l'angle de l'arc).
    fn polyligne(&self, s: &[(P3, f64)], fermee: bool, repere: &Repere) -> (Trajet, Vec<f64>) {
        let image = |p: P3| repere.point(p).map(|c| c * self.facteur);
        let mut r: Trajet = Vec::new();
        let zs = s.iter().map(|p| image(p.0)[2]).collect();
        let Some(premier) = s.first() else { return (r, zs) };
        let plan = |p: P3| {
            let q = image(p);
            (q[0], q[1])
        };
        r.push(plan(premier.0));
        let suite = s.iter().skip(1).chain(fermee.then_some(premier));
        for ((a, renflement), (b, _)) in s.iter().zip(suite) {
            if *renflement != 0.0 && a != b {
                // Centre sur la médiatrice, à (1 - r²) / 4r de la corde.
                let k = (1.0 - renflement * renflement) / (4.0 * renflement);
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let c = [(a[0] + b[0]) / 2.0 - k * dy, (a[1] + b[1]) / 2.0 + k * dx];
                let rayon = (a[0] - c[0]).hypot(a[1] - c[1]);
                let t0 = (a[1] - c[1]).atan2(a[0] - c[0]);
                let balayage = 4.0 * renflement.atan();
                let point = |t: f64| {
                    let (sin, cos) = (t0 + t * balayage).sin_cos();
                    plan([c[0] + rayon * cos, c[1] + rayon * sin, a[2]])
                };
                let parts = (balayage.abs() / TAU * 8.0).ceil().max(1.0) as usize;
                let arc = aplatir(point, self.tolerance, parts);
                r.extend(&arc[1..arc.len() - 1]);
            }
            r.push(plan(*b));
        }
        (r, zs)
    }
}

/// B-spline rationnelle, évaluée dans l'intervalle de nœuds `k`.
fn de_boor(degre: usize, k: usize, t: f64, noeuds: &[f64], poles: &[P3], poids: &[f64]) -> P3 {
    let mut d: Vec<[f64; 4]> = (0..=degre)
        .map(|j| {
            let (p, w) = (poles[k - degre + j], poids[k - degre + j]);
            [p[0] * w, p[1] * w, p[2] * w, w]
        })
        .collect();
    for r in 1..=degre {
        for j in (r..=degre).rev() {
            let (a, b) = (noeuds[j + k - degre], noeuds[j + 1 + k - r]);
            let u = if b > a { (t - a) / (b - a) } else { 0.0 };
            d[j] = [0, 1, 2, 3].map(|i| (1.0 - u) * d[j - 1][i] + u * d[j][i]);
        }
    }
    let q = d[degre];
    [q[0] / q[3], q[1] / q[3], q[2] / q[3]]
}

//! Le projet : dessin, réglages et machine dans un seul fichier `.gravcraft`
//! (JSON). Rouvert, il redonne exactement le même G-code, même si le fichier
//! du dessin a changé ou disparu.
//!
//! Tout y est vérifié à l'ouverture : un projet peut venir de quelqu'un
//! d'autre, et une couleur mal formée finirait dans un commentaire du G-code.

use crate::document::{Affectations, Document, Forme, ECHELLE};
use crate::noyau::calques::{Calque, Coupe};
use crate::noyau::gcode::Machine;
use crate::noyau::Message;
use crate::reglages::remplacer;
use base64::{prelude::BASE64_STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const EXTENSION: &str = "gravcraft";
const FORMAT: &str = "gravcraft-projet";
/// À augmenter quand un ancien GravCraft lirait mal un nouveau projet.
/// 2 : rotation, miroir et affectations. Les fichiers 1 viennent d'un essai de la 0.2.
const VERSION: u64 = 2;

#[derive(Serialize, Deserialize)]
struct Fichier {
    format: String,
    version: u64,
    /// Version de GravCraft qui a écrit le fichier : pour information.
    application: String,
    dessin: Dessin,
    unite_mm: f64,
    echelle: f64,
    /// Absents d'un fichier 1, qui ne savait pas tourner le dessin.
    #[serde(default)]
    rotation: f64,
    #[serde(default)]
    miroir: bool,
    position: (f64, f64),
    /// Contours changés de calque : couleur, numéros dans le fichier.
    #[serde(default)]
    affectations: BTreeMap<String, Vec<usize>>,
    calques: Vec<Calque>,
    machine: Machine,
    #[serde(default)]
    notes: String,
    /// Copie de secours : le projet dont elle vient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projet: Option<PathBuf>,
}

/// Contenu du fichier d'origine : en clair si possible, sinon en base 64.
#[derive(Serialize, Deserialize)]
struct Dessin {
    chemin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    texte: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base64: Option<String>,
}

pub struct Projet {
    pub document: Document,
    pub machine: Machine,
    /// Seulement dans une copie de secours.
    pub origine: Option<PathBuf>,
}

pub fn est_projet(chemin: &Path) -> bool {
    chemin.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

pub fn ecrire(chemin: &Path, d: &Document, machine: &Machine, origine: Option<&Path>) -> io::Result<()> {
    let (texte, base64) = match std::str::from_utf8(&d.octets) {
        Ok(t) => (Some(t.to_string()), None),
        Err(_) => (None, Some(BASE64_STANDARD.encode(&d.octets))),
    };
    let mut affectations: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (&n, couleur) in &d.affectations {
        affectations.entry(couleur.clone()).or_default().push(n);
    }
    let f = Fichier {
        format: FORMAT.into(),
        version: VERSION,
        application: env!("CARGO_PKG_VERSION").into(),
        dessin: Dessin { chemin: d.chemin.to_string_lossy().into_owned(), texte, base64 },
        unite_mm: d.unite_mm,
        echelle: d.forme.echelle,
        rotation: d.forme.rotation,
        miroir: d.forme.miroir,
        position: d.position,
        affectations,
        calques: d.calques.clone(),
        machine: machine.clone(),
        notes: d.notes.clone(),
        projet: origine.map(Path::to_path_buf),
    };
    if let Some(p) = chemin.parent() {
        std::fs::create_dir_all(p)?;
    }
    remplacer(chemin, serde_json::to_string_pretty(&f)?.as_bytes())
}

pub fn lire(chemin: &Path) -> Result<Projet, Message> {
    let fichier = chemin.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let refus = |e: String| Message::new("projet_illisible").avec("fichier", &fichier).avec("erreur", e);
    let texte = std::fs::read_to_string(chemin).map_err(|e| refus(e.to_string()))?;
    let v: Value = serde_json::from_str(&texte).map_err(|e| refus(e.to_string()))?;
    if v["format"] != FORMAT {
        return Err(Message::new("projet_etranger").avec("fichier", &fichier));
    }
    if v["version"].as_u64().is_some_and(|n| n > VERSION) {
        let par = v["application"].as_str().unwrap_or("?");
        return Err(Message::new("projet_trop_recent").avec("fichier", &fichier).avec("version", par));
    }
    // Une valeur absente ne doit pas être remplacée en silence.
    for champ in ["s_max", "largeur", "hauteur", "mode_puissance", "annuler_g92"] {
        if v["machine"].get(champ).is_none() {
            return Err(refus(format!("machine.{champ}")));
        }
    }
    for champ in ["rotation", "miroir", "affectations"] {
        if v["version"] != 1 && v.get(champ).is_none() {
            return Err(refus(champ.into()));
        }
    }
    let f: Fichier = serde_json::from_value(v).map_err(|e| refus(e.to_string()))?;
    verifier(&f).map_err(|champ| refus(champ.into()))?;
    let octets: Arc<[u8]> = match (f.dessin.texte, f.dessin.base64) {
        (Some(t), None) => t.into_bytes().into(),
        (None, Some(b)) => BASE64_STANDARD.decode(b).map_err(|e| refus(e.to_string()))?.into(),
        _ => return Err(refus("dessin".into())),
    };
    let source = Path::new(&f.dessin.chemin);
    let affectations: Affectations =
        f.affectations.iter().flat_map(|(c, n)| n.iter().map(move |&n| (n, c.clone()))).collect();
    let forme = Forme { echelle: f.echelle, rotation: f.rotation, miroir: f.miroir };
    let mut document = Document::charger(source, octets, forme, f.unite_mm, affectations, &f.calques, &Coupe::default())?;
    // Une couleur sans calque aurait reçu des réglages inventés.
    if document.calques.len() != f.calques.len() {
        return Err(refus("calques".into()));
    }
    document.position = f.position;
    document.notes = f.notes;
    Ok(Projet { document, machine: f.machine, origine: f.projet })
}

/// Premier champ fautif.
fn verifier(f: &Fichier) -> Result<(), &'static str> {
    let couleur = |c: &str| {
        c.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F')))
    };
    let mut vues = HashSet::new();
    let (x, y) = f.position;
    for (bon, champ) in [
        (f.machine.valide(), "machine"),
        ((1e-6..=1e6).contains(&f.unite_mm), "unite_mm"),
        ((ECHELLE.0..=ECHELLE.1).contains(&f.echelle), "echelle"),
        ((0.0..360.0).contains(&f.rotation), "rotation"),
        (x.abs() <= 1e6 && y.abs() <= 1e6, "position"),
        (f.calques.iter().all(|c| couleur(&c.couleur) && c.valider().is_empty() && vues.insert(&c.couleur)), "calques"),
    ] {
        if !bon {
            return Err(champ);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noyau::gcode::Mode;
    use crate::noyau::programme::produire;

    fn dossier(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gravcraft-projet-{}-{nom}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn plaque() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("exemples/plaque.svg")
    }

    /// Critère de la 0.2 : le même G-code, le dessin d'origine disparu.
    #[test]
    fn projet_rouvert_meme_gcode() {
        let d = dossier("gcode");
        // SVG, DXF en UTF-8, et DXF qui n'en est pas.
        let dxf = "0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n8\n0\n62\n1\n10\n30\n20\n40\n40\n7.3\n0\nENDSEC\n999\ncalque ";
        let mut latin = dxf.as_bytes().to_vec();
        latin.extend_from_slice(b"\xe9t\xe9\n0\nEOF\n");
        for (nom, contenu) in [
            ("a.svg", std::fs::read(plaque()).unwrap()),
            ("b.dxf", format!("{dxf}été\n0\nEOF\n").into_bytes()),
            ("c.dxf", latin),
        ] {
            let source = d.join(nom);
            std::fs::write(&source, &contenu).unwrap();
            let mut doc = Document::ouvrir(&source, (400.0, 400.0), &Coupe::default()).unwrap();
            // Des nombres sans écriture décimale courte.
            doc.recharger(1.1 / 3.0, if nom == "a.svg" { 1.0 } else { 25.4 }).unwrap();
            doc.transformer(Forme { rotation: 100.0 / 7.0, miroir: true, ..doc.forme }, (0.5, 1.0)).unwrap();
            if nom == "a.svg" {
                doc.affecter(&[0, 3].into(), "#00A000", &Coupe::default()).unwrap();
                assert_eq!(doc.calques.len(), 3);
            }
            doc.position = (100.0 / 3.0, 0.1 + 0.2);
            doc.notes = "Peuplier « 3 mm »\n2 passes".into();
            doc.calques.reverse();
            doc.calques[0].puissance = 200.0 / 3.0;
            doc.calques[0].passes = 3;
            doc.calques[0].air = true;
            let machine = Machine { s_max: 255.0, mode_puissance: Mode::M3, largeur: 1e4 / 3.0, annuler_g92: true, ..Machine::default() };
            let attendu = produire(&doc.calques, &doc.trajets(), &machine).ok().unwrap().lignes;
            assert!(attendu.len() > 20, "{nom}");

            let p = d.join("p.gravcraft");
            ecrire(&p, &doc, &machine, None).unwrap();
            std::fs::remove_file(&source).unwrap();
            let lu = lire(&p).unwrap();
            assert_eq!(lu.document, doc, "{nom}");
            assert_eq!(lu.machine, machine);
            let obtenu = produire(&lu.document.calques, &lu.document.trajets(), &lu.machine).ok().unwrap().lignes;
            assert_eq!(obtenu, attendu, "{nom}");
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn projet_abime_refuse() {
        let d = dossier("abime");
        let p = d.join("p.gravcraft");
        let doc = Document::ouvrir(&plaque(), (400.0, 400.0), &Coupe::default()).unwrap();
        ecrire(&p, &doc, &Machine::default(), None).unwrap();
        let bon: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let essai = |chemin: &str, valeur: Option<Value>| {
            let mut v = bon.clone();
            let (parent, champ) = chemin.rsplit_once('/').unwrap();
            let objet = v.pointer_mut(parent).unwrap().as_object_mut().unwrap();
            match valeur {
                Some(x) => objet.insert(champ.into(), x),
                None => objet.remove(champ),
            };
            std::fs::write(&p, v.to_string()).unwrap();
            lire(&p).err().map(|m| m.cle)
        };
        assert_eq!(essai("/notes", None), None);
        assert_eq!(essai("/format", Some("autre".into())), Some("projet_etranger"));
        assert_eq!(essai("/version", Some(3.into())), Some("projet_trop_recent"));
        for (chemin, valeur) in [
            ("/version", None),
            ("/rotation", None),
            ("/rotation", Some(360.into())),
            ("/miroir", Some(1.into())),
            ("/affectations", None),
            // Couleur sans calque, qui recevrait des réglages inventés.
            ("/affectations", Some(serde_json::json!({"#00A000": [0]}))),
            ("/calques", Some(serde_json::json!([]))),
            ("/calques", None),
            ("/echelle", Some(0.into())),
            ("/echelle", Some(Value::Null)),
            ("/unite_mm", Some((-1).into())),
            ("/machine/s_max", None),
            ("/machine/s_max", Some(0.into())),
            ("/machine/largeur", Some("400".into())),
            ("/dessin/texte", None),
            ("/dessin/base64", Some("AAAA".into())),
            ("/calques/0/vitesse", Some(0.into())),
            ("/calques/0/puissance", Some(101.into())),
            ("/calques/0/passes", Some((-1).into())),
            // Le commentaire du G-code deviendrait une commande.
            ("/calques/0/couleur", Some("#0000FF\nM3 S1000".into())),
            ("/calques/0/couleur", Some("#0000ff".into())),
            ("/calques/0/couleur", Some("#FF0000".into())),
        ] {
            assert_eq!(essai(chemin, valeur.clone()), Some("projet_illisible"), "{chemin} {valeur:?}");
        }
        assert_eq!(essai("/dessin/texte", Some("<svg".into())), Some("import_illisible"));
        for texte in ["", "[]", "{", "null"] {
            std::fs::write(&p, texte).unwrap();
            assert!(lire(&p).is_err(), "{texte}");
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}

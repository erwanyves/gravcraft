//! Traduction (français, anglais) et mise en mots des messages du noyau.
//! Langue du système, ou variable GRAVCRAFT_LANG ; anglais à défaut.

use crate::noyau::Message;
use std::collections::HashMap;
use std::sync::OnceLock;

type Catalogue = HashMap<String, String>;

fn catalogues() -> &'static (Catalogue, Catalogue) {
    static C: OnceLock<(Catalogue, Catalogue)> = OnceLock::new();
    C.get_or_init(|| {
        let lire = |t| serde_json::from_str(t).expect("catalogue de traduction");
        (lire(include_str!("locales/fr.json")), lire(include_str!("locales/en.json")))
    })
}

pub fn francais() -> bool {
    static F: OnceLock<bool> = OnceLock::new();
    *F.get_or_init(|| {
        std::env::var("GRAVCRAFT_LANG")
            .ok()
            .or_else(sys_locale::get_locale)
            .is_some_and(|l| l.to_lowercase().starts_with("fr"))
    })
}

pub fn tr(cle: &str) -> &str {
    let (fr, en) = catalogues();
    if francais() { fr } else { en }.get(cle).map_or(cle, String::as_str)
}

/// `{nom}` remplacé par sa valeur, en une passe : une valeur qui contient des
/// accolades n'est pas relue.
pub fn remplir(modele: &str, valeurs: &[(&str, String)]) -> String {
    let mut r = String::new();
    let mut reste = modele;
    while let Some(i) = reste.find('{') {
        r.push_str(&reste[..i]);
        reste = &reste[i..];
        let fin = reste.find('}').map_or(reste.len(), |f| f + 1);
        let nom = reste[..fin].trim_matches(['{', '}']);
        match valeurs.iter().find(|v| v.0 == nom) {
            Some((_, v)) => r.push_str(v),
            None => r.push_str(&reste[..fin]),
        }
        reste = &reste[fin..];
    }
    r + reste
}

pub fn texte(m: &Message) -> String {
    let valeurs: Vec<_> = m
        .arguments
        .iter()
        .map(|(n, v)| (*n, if *n == "champ" { tr(&format!("champ_{v}")).to_string() } else { v.clone() }))
        .collect();
    remplir(tr(m.cle), &valeurs)
}

/// 1 h 02 min 05 s, 3 min 20 s, 12 s.
pub fn duree(secondes: f64) -> String {
    let s = secondes.round() as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s:02} s"),
        (h, m, s) => format!("{h} h {m:02} min {s:02} s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noms(t: &str) -> Vec<&str> {
        let mut n: Vec<_> = t.split('{').skip(1).filter_map(|r| r.split('}').next()).collect();
        n.sort();
        n
    }

    #[test]
    fn les_deux_catalogues_se_correspondent() {
        let (fr, en) = catalogues();
        for (cle, t) in fr {
            assert_eq!(noms(t), noms(en.get(cle).unwrap_or_else(|| panic!("{cle} absent de en.json"))), "{cle}");
        }
        assert_eq!(fr.len(), en.len());
    }

    /// Toute clé citée dans le code existe : `tr("…")` et `Message::new("…")`.
    #[test]
    fn toutes_les_cles_existent() {
        let sources = [
            include_str!("app.rs"),
            include_str!("vue.rs"),
            include_str!("document.rs"),
            include_str!("reglages.rs"),
            include_str!("projet.rs"),
            include_str!("matieres.rs"),
            include_str!("import/mod.rs"),
            include_str!("import/svg.rs"),
            include_str!("import/dxf.rs"),
            include_str!("noyau/gcode.rs"),
            include_str!("noyau/calques.rs"),
            include_str!("noyau/lecteur.rs"),
        ];
        let mut vues = 0;
        for s in sources {
            for debut in ["tr(\"", "Message::new(\"", "noter(\""] {
                for r in s.split(debut).skip(1) {
                    let cle = r.split('"').next().unwrap();
                    assert!(catalogues().0.contains_key(cle), "{cle}");
                    vues += 1;
                }
            }
        }
        assert!(vues > 60);
    }

    #[test]
    fn remplissage() {
        assert_eq!(remplir("a {x} b {y}{z}", &[("x", "{y}".into()), ("y", "2".into())]), "a {y} b 2{z}");
    }
}

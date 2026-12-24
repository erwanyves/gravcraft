//! Réglages gardés d'une séance à l'autre, et écriture sûre des fichiers.

use crate::noyau::gcode::Machine;
use crate::noyau::Message;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    pub machine: Machine,
    /// Dernier dossier ouvert.
    pub dossier: String,
    pub chercher_maj: bool,
    /// Écran d'accueil au démarrage.
    pub accueil: bool,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { machine: Machine::default(), dossier: String::new(), chercher_maj: true, accueil: true }
    }
}

pub fn chemin() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("GravCraft").join("reglages.json")
}

/// Fichier absent : première utilisation, on invite à vérifier la machine.
/// Fichier illisible : valeurs par défaut, et on le dit.
pub fn lire(chemin: &Path) -> (Reglages, Option<Message>) {
    let illisible = |e: String| (Reglages::default(), Some(Message::new("reglages_illisibles").avec("erreur", e)));
    let texte = match std::fs::read_to_string(chemin) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return (Reglages::default(), Some(Message::new("machine_a_verifier")))
        }
        Err(e) => return illisible(e.to_string()),
    };
    // serde accepterait un tableau vide à la place d'un objet, sans rien signaler.
    let lecture = serde_json::from_str::<serde_json::Value>(&texte).and_then(|v| {
        if !v.is_object() || v.get("machine").is_some_and(|m| !m.is_object()) {
            return Err(serde::de::Error::custom("objet attendu"));
        }
        serde_json::from_value::<Reglages>(v)
    });
    match lecture {
        Ok(r) => {
            let m = &r.machine;
            let bons = [m.s_max, m.largeur, m.hauteur, m.vitesse_deplacement].iter().all(|v| (1.0..=1e6).contains(v));
            if bons { (r, None) } else { illisible("valeur hors bornes".into()) }
        }
        Err(e) => illisible(e.to_string()),
    }
}

pub fn ecrire(chemin: &Path, r: &Reglages) -> io::Result<()> {
    if let Some(d) = chemin.parent() {
        std::fs::create_dir_all(d)?;
    }
    remplacer(chemin, serde_json::to_string_pretty(r)?.as_bytes())
}

/// Écrit le programme en ASCII, fins de ligne LF.
pub fn ecrire_gcode(chemin: &Path, lignes: &[String]) -> io::Result<()> {
    let texte = lignes.join("\n") + "\n";
    if !texte.is_ascii() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "programme non ASCII"));
    }
    remplacer(chemin, texte.as_bytes())
}

/// Écrit à côté, RELIT, puis remplace la cible : un ancien fichier n'est
/// jamais laissé à moitié écrasé.
fn remplacer(chemin: &Path, octets: &[u8]) -> io::Result<()> {
    let mut nom = chemin.as_os_str().to_owned();
    nom.push(".tmp");
    let provisoire = PathBuf::from(nom);
    let essai = (|| {
        let mut f = std::fs::File::create(&provisoire)?;
        f.write_all(octets)?;
        f.sync_all()?;
        drop(f);
        if std::fs::read(&provisoire)? != octets {
            return Err(io::Error::other("relecture différente du fichier écrit"));
        }
        std::fs::rename(&provisoire, chemin)
    })();
    if essai.is_err() {
        let _ = std::fs::remove_file(&provisoire);
    }
    essai
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aller_retour_et_fichiers_abimes() {
        let d = std::env::temp_dir().join(format!("gravcraft-reglages-{}", std::process::id()));
        let c = d.join("r.json");
        assert_eq!(lire(&c).1.unwrap().cle, "machine_a_verifier");
        let mut r = Reglages::default();
        r.machine.s_max = 255.0;
        ecrire(&c, &r).unwrap();
        assert_eq!(lire(&c), (r, None));
        // Le fichier de la version Python 0.1 se relit.
        std::fs::write(&c, r#"{"machine":{"s_max":500,"largeur":300.0,"decimales":3,"mode_puissance":"M3"},"dossier":"D"}"#).unwrap();
        let (r, avis) = lire(&c);
        assert_eq!((r.machine.s_max, r.machine.largeur, r.dossier.as_str(), avis), (500.0, 300.0, "D", None));
        for mauvais in ["{", "3", "[]", r#"{"machine":[]}"#, r#"{"machine":{"s_max":0}}"#, r#"{"machine":{"annuler_g92":"non"}}"#] {
            std::fs::write(&c, mauvais).unwrap();
            assert_eq!(lire(&c).1.unwrap().cle, "reglages_illisibles", "{mauvais}");
        }
        std::fs::write(&c, "ancien").unwrap();
        assert!(ecrire_gcode(&c, &["é".into()]).is_err());
        assert_eq!(std::fs::read(&c).unwrap(), b"ancien");
        ecrire_gcode(&c, &["G0 X0".into(), "M2".into()]).unwrap();
        assert_eq!(std::fs::read(&c).unwrap(), b"G0 X0\nM2\n");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }
}

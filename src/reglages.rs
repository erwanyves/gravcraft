//! Réglages gardés d'une séance à l'autre, et écriture sûre des fichiers.

use crate::noyau::calques::Coupe;
use crate::noyau::gcode::Machine;
use crate::noyau::Message;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Clair,
    Sombre,
    Systeme,
}

const RECENTS: usize = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reglages {
    /// Machine choisie. Les versions 0.1 ne connaissent qu'elle.
    pub machine: Machine,
    pub autres_machines: Vec<Machine>,
    /// Réglages de départ d'un calque neuf.
    pub coupe_defaut: Coupe,
    /// Fichiers ouverts, le dernier en tête.
    pub recents: Vec<PathBuf>,
    pub theme: Theme,
    /// Vitesses montrées en mm/s ; elles restent gardées en mm/min.
    pub vitesse_mm_s: bool,
    /// Dernier dossier ouvert.
    pub dossier: String,
    pub chercher_maj: bool,
    /// Version que l'alerte de démarrage ne propose plus ; vide : aucune.
    pub version_ignoree: String,
    /// Écran d'accueil au démarrage.
    pub accueil: bool,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages {
            machine: Machine::default(),
            autres_machines: vec![],
            coupe_defaut: Coupe::default(),
            recents: vec![],
            theme: Theme::default(),
            vitesse_mm_s: false,
            dossier: String::new(),
            chercher_maj: true,
            version_ignoree: String::new(),
            accueil: true,
        }
    }
}

impl Reglages {
    /// Met la machine de rang `i` en service ; l'actuelle prend sa place.
    pub fn choisir_machine(&mut self, i: usize) {
        std::mem::swap(&mut self.machine, &mut self.autres_machines[i]);
    }

    /// Prend la machine d'un projet. Rien ne change si la machine en service
    /// donne le même G-code ; sinon une machine connue, à défaut une machine
    /// ajoutée sous un nom qui la distingue. Rend vrai si elle est ajoutée.
    pub fn adopter_machine(&mut self, m: &Machine, nom: &str) -> bool {
        if self.machine.meme_gcode(m) {
            return false;
        }
        if let Some(i) = self.autres_machines.iter().position(|x| x.meme_gcode(m)) {
            self.choisir_machine(i);
            return false;
        }
        let ancienne = std::mem::replace(&mut self.machine, Machine { nom: nom.into(), ..m.clone() });
        self.autres_machines.push(ancienne);
        true
    }

    pub fn noter_recent(&mut self, chemin: &Path) {
        self.recents.retain(|r| r != chemin);
        self.recents.insert(0, chemin.to_path_buf());
        self.recents.truncate(RECENTS);
    }
}

pub fn chemin() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("GravCraft").join("reglages.json")
}

/// Fichier absent : première utilisation, on invite à vérifier la machine.
/// Fichier illisible : valeurs par défaut, et on le dit.
pub fn lire(chemin: &Path) -> (Reglages, Option<Message>) {
    let illisible = |e: String| {
        let copie = mettre_de_cote(chemin);
        (Reglages::default(), Some(Message::new("reglages_illisibles").avec("erreur", e).avec("copie", copie)))
    };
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
            let bons = r.autres_machines.iter().chain([&r.machine]).all(Machine::valide) && r.coupe_defaut.valide();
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

/// Copie un fichier illisible à côté, avant qu'un neuf ne le remplace.
pub fn mettre_de_cote(chemin: &Path) -> String {
    let mut nom = chemin.as_os_str().to_owned();
    nom.push(".illisible");
    let _ = std::fs::copy(chemin, &nom);
    PathBuf::from(nom).display().to_string()
}

/// Écrit à côté, RELIT, puis remplace la cible : un ancien fichier n'est
/// jamais laissé à moitié écrasé.
pub fn remplacer(chemin: &Path, octets: &[u8]) -> io::Result<()> {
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
        r.autres_machines.push(Machine { nom: "CO2".into(), ..Machine::default() });
        r.noter_recent(Path::new("a.svg"));
        ecrire(&c, &r).unwrap();
        assert_eq!(lire(&c), (r, None));
        // Le fichier de la version Python 0.1 se relit.
        std::fs::write(&c, r#"{"machine":{"s_max":500,"largeur":300.0,"decimales":3,"mode_puissance":"M3"},"dossier":"D"}"#).unwrap();
        let (r, avis) = lire(&c);
        assert_eq!((r.machine.s_max, r.machine.largeur, r.dossier.as_str(), avis), (500.0, 300.0, "D", None));
        for mauvais in ["{", "3", "[]", r#"{"machine":[]}"#, r#"{"machine":{"s_max":0}}"#, r#"{"machine":{"annuler_g92":"non"}}"#,
            r#"{"autres_machines":[{"largeur":-1}]}"#, r#"{"coupe_defaut":{"vitesse":0,"puissance":1,"passes":1,"air":false}}"#] {
            std::fs::write(&c, mauvais).unwrap();
            assert_eq!(lire(&c).1.unwrap().cle, "reglages_illisibles", "{mauvais}");
            let copie = d.join("r.json.illisible");
            assert_eq!(std::fs::read_to_string(&copie).unwrap(), mauvais);
            std::fs::remove_file(copie).unwrap();
        }
        std::fs::write(&c, "ancien").unwrap();
        assert!(ecrire_gcode(&c, &["é".into()]).is_err());
        assert_eq!(std::fs::read(&c).unwrap(), b"ancien");
        ecrire_gcode(&c, &["G0 X0".into(), "M2".into()]).unwrap();
        assert_eq!(std::fs::read(&c).unwrap(), b"G0 X0\nM2\n");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn machine_d_un_projet() {
        let mut r = Reglages::default();
        // L'accélération ne change pas le G-code : la machine en service reste.
        assert!(!r.adopter_machine(&Machine { acceleration: 9.0, nom: "X".into(), ..Machine::default() }, "P"));
        assert_eq!(r, Reglages::default());
        let autre = Machine { s_max: 255.0, ..Machine::default() };
        assert!(r.adopter_machine(&autre, "P"));
        assert_eq!((r.machine.s_max, r.machine.nom.as_str(), r.autres_machines.len()), (255.0, "P", 1));
        // Déjà connue : reprise, pas ajoutée une seconde fois.
        r.choisir_machine(0);
        assert!(!r.adopter_machine(&autre, "Q"));
        assert_eq!((r.machine.nom.as_str(), r.autres_machines.len()), ("P", 1));
    }

    #[test]
    fn recents_sans_doublon_et_bornes() {
        let mut r = Reglages::default();
        for i in 0..15 {
            r.noter_recent(Path::new(&i.to_string()));
        }
        r.noter_recent(Path::new("8"));
        assert_eq!((r.recents.len(), r.recents[0].as_path()), (RECENTS, Path::new("8")));
    }
}

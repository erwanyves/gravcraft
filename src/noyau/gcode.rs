//! Post-processeur GRBL (laser à diode).
//!
//! Sécurité, dans le G-code lui-même :
//!   - chaque G0 porte `S0` : il ne tire pas, même si `$32=1` n'est pas activé ;
//!   - le laser est éteint (M5) avant tout changement de calque, et rallumé par
//!     `M4 S0`, jamais par `M4` seul, qui hériterait du S de la console ;
//!   - le programme finit laser éteint (M5) et sans assistance d'air (M9) ;
//!   - tout point hors de la zone fait REFUSER le programme entier.
//!
//! Coordonnées absolues, en millimètres, dans le repère G54. Un décalage posé
//! par le logiciel d'envoi déplace tout le travail ; `annuler_g92` efface ceux
//! de G92, et eux seuls.

use super::calques::{puissance_s, Calque};
use super::geometrie::{boite, extremites_partagees, Trajet};
use super::optimisation::ordonner;
use super::Message;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub type Trajets = HashMap<String, Vec<Trajet>>;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    /// Puissance dynamique (défaut).
    M4,
    /// Puissance constante.
    M3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Machine {
    pub nom: String,
    /// `$30` de GRBL.
    pub s_max: f64,
    pub largeur: f64,
    pub hauteur: f64,
    /// mm/min : `$110` et `$111`, pour l'estimation de durée.
    pub vitesse_deplacement: f64,
    /// mm/s² : `$120` et `$121`, pour l'estimation de durée.
    pub acceleration: f64,
    /// mm : `$11`, pour l'estimation de durée.
    pub ecart_jonction: f64,
    pub mode_puissance: Mode,
    pub annuler_g92: bool,
}

impl Default for Machine {
    fn default() -> Self {
        Machine {
            nom: String::new(),
            s_max: 1000.0,
            largeur: 400.0,
            hauteur: 400.0,
            vitesse_deplacement: 3000.0,
            acceleration: 500.0,
            ecart_jonction: 0.01,
            mode_puissance: Mode::M4,
            annuler_g92: false,
        }
    }
}

impl Machine {
    /// Valeurs plausibles, relues d'un fichier.
    pub fn valide(&self) -> bool {
        [self.s_max, self.largeur, self.hauteur, self.vitesse_deplacement, self.acceleration]
            .iter()
            .all(|v| (1.0..=1e6).contains(v))
            && (0.0..=10.0).contains(&self.ecart_jonction)
    }

    /// Les deux machines donnent-elles le même G-code ?
    pub fn meme_gcode(&self, autre: &Machine) -> bool {
        let cle = |m: &Machine| (m.s_max, m.largeur, m.hauteur, m.mode_puissance, m.annuler_g92);
        cle(self) == cle(autre)
    }
}

/// Un arrondi flottant n'est pas un dépassement.
pub const TOLERANCE_ZONE: f64 = 1e-6;
const DECIMALES: usize = 3;

/// Nombre G-code : zéros de fin retirés, jamais `-0`.
pub fn nombre(valeur: f64, decimales: usize) -> String {
    let texte = format!("{valeur:.decimales$}");
    let texte = if texte.contains('.') { texte.trim_end_matches('0').trim_end_matches('.') } else { &texte };
    if texte == "-0" { "0".into() } else { texte.into() }
}

fn controler_zone<'a>(trajets: impl IntoIterator<Item = &'a Trajet>, m: &Machine) -> Option<Message> {
    let (x0, y0, x1, y1) = boite(trajets)?;
    let t = TOLERANCE_ZONE;
    (x0 < -t || y0 < -t || x1 > m.largeur + t || y1 > m.hauteur + t).then(|| {
        Message::new("hors_zone")
            .mm("xmin", x0)
            .mm("ymin", y0)
            .mm("xmax", x1)
            .mm("ymax", y1)
            .mm("largeur", m.largeur)
            .mm("hauteur", m.hauteur)
    })
}

pub struct Genere {
    /// Vide dès qu'il y a une erreur.
    pub lignes: Vec<String>,
    pub erreurs: Vec<Message>,
    pub avertissements: Vec<Message>,
}

/// Programme des calques actifs, dans l'ordre des calques. À ne pas employer
/// seul : passer par `programme::produire`, qui relit le résultat.
pub fn generer(calques: &[Calque], trajets: &Trajets, machine: &Machine) -> Genere {
    let mut erreurs: Vec<Message> = [
        ("s_max", machine.s_max),
        ("largeur", machine.largeur),
        ("hauteur", machine.hauteur),
        ("vitesse_deplacement", machine.vitesse_deplacement),
    ]
    .into_iter()
    .filter(|(_, v)| !(v.is_finite() && *v > 0.0))
    .map(|(champ, v)| Message::new("machine_invalide").avec("champ", champ).avec("valeur", v))
    .collect();

    let a_couper: Vec<(&Calque, &Vec<Trajet>)> = calques
        .iter()
        .filter(|c| c.actif)
        .filter_map(|c| Some((c, trajets.get(&c.couleur).filter(|t| !t.is_empty())?)))
        .collect();
    if a_couper.is_empty() && erreurs.is_empty() {
        erreurs.push(Message::new("aucun_trajet"));
    }
    erreurs.extend(a_couper.iter().flat_map(|(c, _)| c.valider()));
    if a_couper.iter().flat_map(|(_, t)| t.iter().flatten()).any(|p| !(p.0.is_finite() && p.1.is_finite())) {
        erreurs.push(Message::new("import_non_fini"));
    }
    if erreurs.is_empty() {
        erreurs.extend(controler_zone(a_couper.iter().flat_map(|(_, t)| t.iter()), machine));
    }
    if !erreurs.is_empty() {
        return Genere { lignes: vec![], erreurs, avertissements: vec![] };
    }

    let mode = match machine.mode_puissance {
        Mode::M4 => "M4",
        Mode::M3 => "M3",
    };
    let mut l = vec![
        "; GravCraft - G-code GRBL".to_string(),
        format!(
            "; S max {}, zone {} x {} mm, puissance {mode}",
            nombre(machine.s_max, 0),
            nombre(machine.largeur, 1),
            nombre(machine.hauteur, 1)
        ),
        "G17 G21 G90 G94".into(),
        "G54".into(),
    ];
    if machine.annuler_g92 {
        l.push("G92.1".into());
    }
    l.push("M5".into());
    let mut avertissements = Vec::new();
    let mut position = (0.0, 0.0);
    for (calque, trajets) in a_couper {
        let s = puissance_s(calque.puissance, machine.s_max);
        let f = nombre(calque.vitesse, 0);
        l.push(format!(
            "; Calque {} : {f} mm/min, {} % (S{s}), {} passe(s)",
            calque.couleur,
            nombre(calque.puissance, 1),
            calque.passes
        ));
        l.push("M5".into());
        l.push(if calque.air { "M8" } else { "M9" }.into());
        l.push(format!("{mode} S0"));
        let jonctions = extremites_partagees(trajets);
        if jonctions > 0 {
            avertissements.push(
                Message::new("ordre_jonctions").avec("couleur", &calque.couleur).avec("jonctions", jonctions),
            );
        }
        let ordre = ordonner(trajets, position, true);
        for _ in 0..calque.passes {
            for trajet in &ordre {
                let texte = |p: (f64, f64)| (nombre(p.0, DECIMALES), nombre(p.1, DECIMALES));
                let mut precedent = texte(trajet[0]);
                l.push(format!("G0 X{} Y{} S0", precedent.0, precedent.1));
                let mut premier = true;
                for &p in &trajet[1..] {
                    let point = texte(p);
                    if point == precedent {
                        continue;
                    }
                    let mut ligne = format!("G1 X{} Y{}", point.0, point.1);
                    if premier {
                        ligne += &format!(" S{s} F{f}");
                        premier = false;
                    }
                    l.push(ligne);
                    precedent = point;
                }
                position = trajet[trajet.len() - 1];
            }
        }
    }
    l.extend(["M5", "M9", "G0 X0 Y0 S0", "M2"].map(String::from));
    Genere { lignes: l, erreurs: vec![], avertissements }
}

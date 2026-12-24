//! Un calque par couleur de ligne. Une couleur qui disparaît du dessin n'est
//! jamais détruite : son calque est marqué absent et garde ses réglages.

use super::Message;
use serde::{Deserialize, Serialize};

/// Réglages d'un calque, sans sa couleur : ce qu'on copie, ce que garde une
/// matière, et les valeurs de départ d'un calque neuf.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Coupe {
    pub vitesse: f64,
    pub puissance: f64,
    pub passes: u32,
    pub air: bool,
}

impl Default for Coupe {
    fn default() -> Self {
        Coupe { vitesse: 1000.0, puissance: 20.0, passes: 1, air: false }
    }
}

impl Coupe {
    pub fn valide(&self) -> bool {
        Calque::new("", self).valider().is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Calque {
    /// `#RRGGBB` : identité du calque.
    pub couleur: String,
    /// Nom donné par l'utilisateur ; vide : la couleur suffit.
    #[serde(default)]
    pub nom: String,
    /// mm/min.
    pub vitesse: f64,
    /// % de la puissance maximale (S max de la machine).
    pub puissance: f64,
    pub passes: u32,
    pub actif: bool,
    /// Assistance d'air (M8 / M9).
    pub air: bool,
    /// La couleur est dans le dessin : recalculé à chaque lecture.
    #[serde(skip)]
    pub present: bool,
}

pub const VITESSE: (f64, f64) = (1.0, 100_000.0);
pub const PUISSANCE: (f64, f64) = (0.0, 100.0);
pub const PASSES: (u32, u32) = (1, 100);

impl Calque {
    pub fn new(couleur: &str, coupe: &Coupe) -> Self {
        let Coupe { vitesse, puissance, passes, air } = *coupe;
        Calque { couleur: couleur.to_string(), nom: String::new(), vitesse, puissance, passes, actif: true, air, present: true }
    }

    pub fn coupe(&self) -> Coupe {
        Coupe { vitesse: self.vitesse, puissance: self.puissance, passes: self.passes, air: self.air }
    }

    /// Prend ces réglages ; la couleur et « actif » ne changent pas.
    pub fn appliquer(&mut self, coupe: &Coupe) {
        let Coupe { vitesse, puissance, passes, air } = *coupe;
        *self = Calque { vitesse, puissance, passes, air, ..self.clone() };
    }

    /// Erreurs du calque ; vide s'il est bon. NaN est hors de tout intervalle.
    pub fn valider(&self) -> Vec<Message> {
        [
            ("vitesse", self.vitesse, VITESSE),
            ("puissance", self.puissance, PUISSANCE),
            ("passes", self.passes as f64, (PASSES.0 as f64, PASSES.1 as f64)),
        ]
        .into_iter()
        .filter(|(_, v, (bas, haut))| !(bas <= v && v <= haut))
        .map(|(champ, v, (bas, haut))| {
            Message::new("hors_bornes")
                .avec("couleur", &self.couleur)
                .avec("champ", champ)
                .avec("valeur", v)
                .avec("min", bas)
                .avec("max", haut)
        })
        .collect()
    }
}

/// Couleurs proposées aux calques créés dans l'application.
pub const PALETTE: [&str; 16] = [
    "#0000FF", "#FF0000", "#00A000", "#FF8000", "#8000FF", "#00B0B0", "#FF00FF", "#000000", //
    "#804000", "#808080", "#D0A000", "#80C000", "#004080", "#FF80C0", "#800000", "#4080FF",
];

/// Première couleur de la palette sans calque ; au-delà, une teinte neuve.
pub fn couleur_libre(calques: &[Calque]) -> String {
    let libre = |c: &str| calques.iter().all(|x| x.couleur != c);
    let autres = (1u32..).map(|i| format!("#{:06X}", i.wrapping_mul(0x9E_3779) & 0xFF_FFFF));
    PALETTE.iter().map(|c| c.to_string()).chain(autres).find(|c| libre(c)).unwrap()
}

/// Accorde les calques aux couleurs du dessin : ordre et réglages conservés,
/// couleurs neuves ajoutées à la fin, couleurs disparues marquées absentes.
pub fn fusionner(existants: &[Calque], couleurs: &[String], defaut: &Coupe) -> Vec<Calque> {
    let mut resultat: Vec<Calque> = existants
        .iter()
        .map(|c| Calque { present: couleurs.contains(&c.couleur), ..c.clone() })
        .collect();
    for couleur in couleurs {
        if !resultat.iter().any(|c| &c.couleur == couleur) {
            resultat.push(Calque::new(couleur, defaut));
        }
    }
    resultat
}

/// Puissance en % → valeur S de GRBL (entier le plus proche).
pub fn puissance_s(puissance: f64, s_max: f64) -> i64 {
    (puissance / 100.0 * s_max + 0.5).floor() as i64
}

//! Un calque par couleur de ligne. Une couleur qui disparaît du dessin n'est
//! jamais détruite : son calque est marqué absent et garde ses réglages.

use super::Message;

#[derive(Clone, Debug, PartialEq)]
pub struct Calque {
    /// `#RRGGBB` : identité du calque.
    pub couleur: String,
    /// mm/min.
    pub vitesse: f64,
    /// % de la puissance maximale (S max de la machine).
    pub puissance: f64,
    pub passes: u32,
    pub actif: bool,
    /// Assistance d'air (M8 / M9).
    pub air: bool,
    pub present: bool,
}

pub const VITESSE: (f64, f64) = (1.0, 100_000.0);
pub const PUISSANCE: (f64, f64) = (0.0, 100.0);
pub const PASSES: (u32, u32) = (1, 100);

impl Calque {
    pub fn new(couleur: &str) -> Self {
        Calque {
            couleur: couleur.to_string(),
            vitesse: 1000.0,
            puissance: 20.0,
            passes: 1,
            actif: true,
            air: false,
            present: true,
        }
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

/// Accorde les calques aux couleurs du dessin : ordre et réglages conservés,
/// couleurs neuves ajoutées à la fin, couleurs disparues marquées absentes.
pub fn fusionner(existants: &[Calque], couleurs: &[String]) -> Vec<Calque> {
    let mut resultat: Vec<Calque> = existants
        .iter()
        .map(|c| Calque { present: couleurs.contains(&c.couleur), ..c.clone() })
        .collect();
    for couleur in couleurs {
        if !resultat.iter().any(|c| &c.couleur == couleur) {
            resultat.push(Calque::new(couleur));
        }
    }
    resultat
}

/// Puissance en % → valeur S de GRBL (entier le plus proche).
pub fn puissance_s(puissance: f64, s_max: f64) -> i64 {
    (puissance / 100.0 * s_max + 0.5).floor() as i64
}

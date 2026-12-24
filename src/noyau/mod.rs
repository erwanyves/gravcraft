//! Calcul de GravCraft, sans interface : trajets, calques, ordre de coupe,
//! G-code GRBL, et un simulateur qui relit le G-code produit.
//!
//! Portage du noyau Python de l'atelier FreeCAD (`laserburn_noyau` 0.1). Les
//! deux doivent rendre le MÊME G-code : `tests/reference.rs` le vérifie sur
//! des cas produits par le noyau Python (`outils/references.py`).

pub mod calques;
pub mod duree;
pub mod gcode;
pub mod geometrie;
pub mod lecteur;
pub mod optimisation;
pub mod programme;

/// Erreur ou avertissement : clé de traduction et arguments. Le noyau ne
/// traduit rien, l'interface choisit comment le dire.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub cle: &'static str,
    pub arguments: Vec<(&'static str, String)>,
}

impl Message {
    pub fn new(cle: &'static str) -> Self {
        Message { cle, arguments: Vec::new() }
    }
    pub fn avec(mut self, nom: &'static str, valeur: impl ToString) -> Self {
        self.arguments.push((nom, valeur.to_string()));
        self
    }
    /// Nombre à trois décimales au plus.
    pub fn mm(self, nom: &'static str, valeur: f64) -> Self {
        self.avec(nom, gcode::nombre(valeur, 3))
    }
}

//! Produire un programme ET le contrôler : seul point d'entrée à employer par
//! l'interface. Le programme est relu mode laser (`$32`) supposé INACTIF,
//! l'hypothèse la plus défavorable, et toute anomalie le refuse en entier.

use super::calques::Calque;
use super::gcode::{generer, Machine, Trajets};
use super::lecteur::{controler, lire, statistiques, Lecture, Statistiques};
use super::Message;

pub struct Programme {
    pub lignes: Vec<String>,
    pub lecture: Lecture,
    pub stats: Statistiques,
    pub avertissements: Vec<Message>,
}

pub fn produire(calques: &[Calque], trajets: &Trajets, machine: &Machine) -> Result<Programme, Vec<Message>> {
    let genere = generer(calques, trajets, machine);
    if !genere.erreurs.is_empty() {
        return Err(genere.erreurs);
    }
    let lecture = lire(&genere.lignes);
    let mut erreurs = lecture.erreurs.clone();
    erreurs.extend(controler(&lecture, machine, false));
    if !erreurs.is_empty() {
        return Err(erreurs);
    }
    let stats = statistiques(&lecture, machine);
    Ok(Programme { lignes: genere.lignes, lecture, stats, avertissements: genere.avertissements })
}

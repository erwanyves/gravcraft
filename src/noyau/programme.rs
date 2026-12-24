//! Produire un programme ET le contrôler : seul point d'entrée à employer par
//! l'interface. Le programme est relu mode laser (`$32`) supposé INACTIF,
//! l'hypothèse la plus défavorable, et toute anomalie le refuse en entier.

use super::calques::Calque;
use super::duree::instants;
use super::gcode::{generer, Machine, Trajets};
use super::lecteur::{controler, lire, statistiques, Lecture, Statistiques};
use super::Message;

pub struct Programme {
    pub lignes: Vec<String>,
    pub lecture: Lecture,
    pub stats: Statistiques,
    /// Instant (s) où finit chaque mouvement de `lecture`.
    pub instants: Vec<f64>,
    pub avertissements: Vec<Message>,
}

impl Programme {
    /// Durée estimée (s).
    pub fn duree(&self) -> f64 {
        self.instants.last().copied().unwrap_or(0.0)
    }

    /// Mouvements faits à l'instant `t` (s) : partie entière, mouvements
    /// finis ; partie décimale, avancement du suivant.
    pub fn avancement(&self, t: f64) -> f64 {
        let finis = self.instants.partition_point(|&x| x <= t);
        let Some(fin) = self.instants.get(finis) else { return finis as f64 };
        let debut = if finis == 0 { 0.0 } else { self.instants[finis - 1] };
        finis as f64 + ((t - debut) / (fin - debut)).clamp(0.0, 1.0)
    }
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
    let instants = instants(&lecture, machine);
    Ok(Programme { lignes: genere.lignes, lecture, stats, instants, avertissements: genere.avertissements })
}

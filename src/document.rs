//! Le dessin ouvert. Il n'est pas éditable : on ne règle que son échelle, sa
//! position (coin bas gauche de son encombrement) et ses calques.

use crate::import::importer;
use crate::noyau::calques::{fusionner, Calque};
use crate::noyau::gcode::{Trajets, TOLERANCE_ZONE};
use crate::noyau::geometrie::{boite, chainer, Trajet};
use crate::noyau::Message;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// mm, sur le dessin à l'échelle.
const TOLERANCE: f64 = 0.01;

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub chemin: PathBuf,
    pub unite_mm: f64,
    pub echelle: f64,
    pub sans_unite: bool,
    pub messages: Vec<Message>,
    pub calques: Vec<Calque>,
    pub position: (f64, f64),
    pub taille: (f64, f64),
    /// Trajets, coin bas gauche de l'encombrement en (0, 0).
    locaux: Trajets,
}

impl Document {
    /// Calques neufs, échelle 1, position du fichier. Un dessin qui sort de la
    /// zone est ramené au coin de l'origine, et on le DIT.
    pub fn ouvrir(chemin: &Path, zone: (f64, f64)) -> Result<Self, Message> {
        let mut d = Self::charger(chemin, 1.0, 1.0, &[])?;
        if !d.vide() && !d.dans_zone(zone) {
            let (x, y) = std::mem::take(&mut d.position);
            d.messages.push(Message::new("dessin_deplace").mm("x", x).mm("y", y));
        }
        Ok(d)
    }

    /// Relit le fichier : les courbes sont recalculées à l'échelle voulue.
    /// Calques et position gardés. En cas d'échec, rien ne change.
    pub fn recharger(&mut self, echelle: f64, unite_mm: f64) -> Result<(), Message> {
        let position = self.position;
        *self = Self::charger(&self.chemin, echelle, unite_mm, &self.calques)?;
        self.position = position;
        Ok(())
    }

    fn charger(chemin: &Path, echelle: f64, unite_mm: f64, calques: &[Calque]) -> Result<Self, Message> {
        let lu = importer(chemin, TOLERANCE / echelle, unite_mm)?;
        let mut ordre = Vec::new();
        let mut par_couleur: HashMap<String, Vec<Trajet>> = HashMap::new();
        for (couleur, mut polylignes) in lu.traces {
            polylignes.iter_mut().flatten().for_each(|p| *p = (p.0 * echelle, p.1 * echelle));
            if !par_couleur.contains_key(&couleur) {
                ordre.push(couleur.clone());
            }
            par_couleur.entry(couleur).or_default().extend(polylignes);
        }
        // Même couleur, bouts qui se touchent : un seul trajet.
        let mut locaux: Trajets = par_couleur.into_iter().map(|(c, p)| (c, chainer(&p))).collect();
        let (x0, y0, x1, y1) = boite(locaux.values().flatten()).unwrap_or_default();
        locaux.values_mut().flatten().flatten().for_each(|p| *p = (p.0 - x0, p.1 - y0));
        Ok(Document {
            chemin: chemin.to_path_buf(),
            unite_mm,
            echelle,
            sans_unite: lu.sans_unite,
            messages: lu.messages,
            calques: fusionner(calques, &ordre),
            position: (x0, y0),
            taille: (x1 - x0, y1 - y0),
            locaux,
        })
    }

    pub fn vide(&self) -> bool {
        self.locaux.is_empty()
    }

    /// Trajets par couleur, à leur place dans la zone de travail.
    pub fn trajets(&self) -> Trajets {
        let (dx, dy) = self.position;
        let mut t = self.locaux.clone();
        t.values_mut().flatten().flatten().for_each(|p| *p = (p.0 + dx, p.1 + dy));
        t
    }

    pub fn centrer(&mut self, zone: (f64, f64)) {
        self.position = ((zone.0 - self.taille.0) / 2.0, (zone.1 - self.taille.1) / 2.0);
    }

    pub fn dans_zone(&self, zone: (f64, f64)) -> bool {
        let ((x, y), t) = (self.position, TOLERANCE_ZONE);
        x >= -t && y >= -t && x + self.taille.0 <= zone.0 + t && y + self.taille.1 <= zone.1 + t
    }
}

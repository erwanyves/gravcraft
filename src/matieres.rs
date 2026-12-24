//! Bibliothèque de matières : des réglages de calque retrouvés par matière,
//! épaisseur et opération. Les appliquer les COPIE dans le calque : changer la
//! bibliothèque ne change jamais un projet existant.

use crate::noyau::calques::Coupe;
use crate::noyau::Message;
use crate::reglages::{mettre_de_cote, remplacer};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

const FORMAT: &str = "gravcraft-matieres";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Matiere {
    pub nom: String,
    /// mm ; 0 : sans objet.
    pub epaisseur: f64,
    /// « Découpe », « Gravure »…
    pub operation: String,
    pub coupe: Coupe,
}

#[derive(Serialize, Deserialize)]
struct Fichier {
    format: String,
    matieres: Vec<Matiere>,
}

/// Contenu d'un fichier de matières ; tout est refusé si une seule est fausse.
pub fn importer(chemin: &Path) -> Result<Vec<Matiere>, String> {
    let texte = std::fs::read_to_string(chemin).map_err(|e| e.to_string())?;
    let f: Fichier = serde_json::from_str(&texte).map_err(|e| e.to_string())?;
    if f.format != FORMAT {
        return Err(format!("format {}", f.format));
    }
    match f.matieres.iter().find(|m| !(m.coupe.valide() && (0.0..=1000.0).contains(&m.epaisseur))) {
        Some(m) => Err(m.nom.clone()),
        None => Ok(f.matieres),
    }
}

/// Bibliothèque enregistrée. Un fichier illisible est mis de côté, pas écrasé.
pub fn lire(chemin: &Path) -> (Vec<Matiere>, Option<Message>) {
    if !chemin.exists() {
        return (vec![], None);
    }
    match importer(chemin) {
        Ok(m) => (m, None),
        Err(e) => {
            let copie = mettre_de_cote(chemin);
            (vec![], Some(Message::new("matieres_illisibles").avec("erreur", e).avec("copie", copie)))
        }
    }
}

pub fn ecrire(chemin: &Path, matieres: &[Matiere]) -> io::Result<()> {
    if let Some(d) = chemin.parent() {
        std::fs::create_dir_all(d)?;
    }
    let f = Fichier { format: FORMAT.into(), matieres: matieres.to_vec() };
    remplacer(chemin, serde_json::to_string_pretty(&f)?.as_bytes())
}

/// Ajoute celles qui manquent ; rend leur nombre.
pub fn fusionner(existantes: &mut Vec<Matiere>, neuves: Vec<Matiere>) -> usize {
    let avant = existantes.len();
    for m in neuves {
        if !existantes.contains(&m) {
            existantes.push(m);
        }
    }
    existantes.len() - avant
}

/// Rangs par nom, puis épaisseur, puis opération.
pub fn ordre(matieres: &[Matiere]) -> Vec<usize> {
    let mut rangs: Vec<usize> = (0..matieres.len()).collect();
    rangs.sort_by(|&a, &b| {
        let (a, b) = (&matieres[a], &matieres[b]);
        (a.nom.to_lowercase().cmp(&b.nom.to_lowercase()))
            .then(a.epaisseur.total_cmp(&b.epaisseur))
            .then(a.operation.to_lowercase().cmp(&b.operation.to_lowercase()))
    });
    rangs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matiere(nom: &str, epaisseur: f64) -> Matiere {
        Matiere { nom: nom.into(), epaisseur, operation: "Découpe".into(), coupe: Coupe { vitesse: 250.0, puissance: 90.5, passes: 2, air: true } }
    }

    #[test]
    fn aller_retour_fusion_et_fichier_abime() {
        let d = std::env::temp_dir().join(format!("gravcraft-matieres-{}", std::process::id()));
        let c = d.join("matieres.json");
        assert_eq!(lire(&c), (vec![], None));
        let mut m = vec![matiere("Peuplier", 5.0), matiere("acrylique", 3.0), matiere("Peuplier", 3.0)];
        ecrire(&c, &m).unwrap();
        assert_eq!(lire(&c), (m.clone(), None));
        assert_eq!(ordre(&m), [1, 2, 0]);
        assert_eq!(fusionner(&mut m, vec![matiere("Peuplier", 3.0), matiere("Liège", 2.0)]), 1);
        for mauvais in ["{", "[]", r#"{"format":"x","matieres":[]}"#, &std::fs::read_to_string(&c).unwrap().replace("90.5", "900")] {
            std::fs::write(&c, mauvais).unwrap();
            assert_eq!(lire(&c).1.unwrap().cle, "matieres_illisibles", "{mauvais}");
            assert_eq!(std::fs::read_to_string(d.join("matieres.json.illisible")).unwrap(), mauvais);
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}

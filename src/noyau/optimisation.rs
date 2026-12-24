//! Ordre de coupe d'un calque : les intérieurs d'abord (sinon la pièce
//! découpée bouge avant ses trous), puis le plus proche voisin.

use super::geometrie::{aire_signee, boite, distance, est_fermee, point_dans_polygone, Point, Trajet};

/// Nombre de trajets FERMÉS, de plus grande aire, qui entourent chaque trajet.
pub fn profondeurs(trajets: &[Trajet]) -> Vec<usize> {
    let fermes: Vec<_> = trajets
        .iter()
        .enumerate()
        .filter(|(_, t)| est_fermee(t))
        .map(|(i, t)| (i, aire_signee(t).abs(), boite([t]).unwrap()))
        .collect();
    trajets
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let aire = fermes.iter().find(|f| f.0 == i).map_or(0.0, |f| f.1);
            let (x, y) = t[0];
            fermes
                .iter()
                .filter(|(j, a, b)| {
                    *j != i
                        && *a > aire
                        // Rejet rapide, sans effet sur le résultat.
                        && b.0 <= x && x <= b.2 && b.1 <= y && y <= b.3
                        && point_dans_polygone(t[0], &trajets[*j])
                })
                .count()
        })
        .collect()
}

/// Point d'attaque le plus proche : (distance, rang du sommet).
/// Fermé : n'importe quel sommet. Ouvert : l'un des deux bouts.
fn attaque(t: &Trajet, point: Point) -> (f64, usize) {
    if est_fermee(t) {
        let mut mieux = (f64::INFINITY, 0);
        for (k, &p) in t[..t.len() - 1].iter().enumerate() {
            let d = distance(p, point);
            if d < mieux.0 {
                mieux = (d, k);
            }
        }
        mieux
    } else {
        let (debut, fin) = (distance(t[0], point), distance(t[t.len() - 1], point));
        if fin < debut { (fin, t.len() - 1) } else { (debut, 0) }
    }
}

fn depuis(t: &Trajet, k: usize) -> Trajet {
    if est_fermee(t) {
        let corps = &t[..t.len() - 1];
        let mut r: Trajet = corps[k..].iter().chain(&corps[..k]).copied().collect();
        r.push(r[0]);
        r
    } else if k > 0 {
        t.iter().rev().copied().collect()
    } else {
        t.clone()
    }
}

pub fn ordonner(trajets: &[Trajet], depart: Point, interieurs_dabord: bool) -> Vec<Trajet> {
    let prof = if interieurs_dabord { profondeurs(trajets) } else { vec![0; trajets.len()] };
    let mut position = depart;
    let mut resultat = Vec::with_capacity(trajets.len());
    for niveau in (0..=prof.iter().copied().max().unwrap_or(0)).rev() {
        let mut restants: Vec<&Trajet> =
            trajets.iter().zip(&prof).filter(|(_, &p)| p == niveau).map(|(t, _)| t).collect();
        while !restants.is_empty() {
            let mut mieux = (f64::INFINITY, 0, 0);
            for (r, t) in restants.iter().enumerate() {
                let (d, k) = attaque(t, position);
                if d < mieux.0 {
                    mieux = (d, r, k);
                }
            }
            let t = depuis(restants.remove(mieux.1), mieux.2);
            position = t[t.len() - 1];
            resultat.push(t);
        }
    }
    resultat
}

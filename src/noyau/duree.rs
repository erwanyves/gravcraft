//! Durée d'un programme, calculée comme le planificateur de GRBL 1.1 :
//! accélérations, ralentissement aux angles (`$11`), et 15 blocs d'avance
//! seulement, ce qui freine les courbes faites de très petits segments.
//!
//! Reste une estimation : le débit de la liaison série et la réactivité du
//! logiciel d'envoi ne sont pas comptés.

use super::gcode::Machine;
use super::geometrie::distance;
use super::lecteur::Lecture;

/// Blocs que GRBL regarde en avance.
const TAMPON: usize = 15;

struct Bloc {
    rang: usize,
    longueur: f64,
    direction: (f64, f64),
    /// mm/s et mm/s², le long du trajet.
    vitesse: f64,
    acceleration: f64,
    /// Carré de la vitesse d'entrée.
    entree: f64,
}

/// Vecteur unitaire → facteur qui respecte la limite de chaque axe.
fn par_axe(u: (f64, f64)) -> f64 {
    1.0 / u.0.abs().max(u.1.abs())
}

/// Instant (s) où finit chaque mouvement de la lecture.
pub fn instants(l: &Lecture, machine: &Machine) -> Vec<f64> {
    let rapide = machine.vitesse_deplacement / 60.0;
    let mut blocs: Vec<Bloc> = Vec::new();
    for (rang, m) in l.mouvements.iter().enumerate() {
        let longueur = distance(m.de, m.a);
        if longueur == 0.0 {
            continue;
        }
        let u = ((m.a.0 - m.de.0) / longueur, (m.a.1 - m.de.1) / longueur);
        let limite = rapide * par_axe(u);
        let vitesse = match m.f {
            Some(f) if !m.rapide && f > 0.0 => limite.min(f / 60.0),
            _ => limite,
        };
        let entree = match blocs.last() {
            // Une ligne entre deux mouvements (M3, M4, M5, M8, M9) vide le tampon.
            Some(p) if l.mouvements[p.rang].ligne + 1 == l.mouvements[rang].ligne => {
                virage(p.direction, u, machine).min(p.vitesse.powi(2)).min(vitesse.powi(2))
            }
            _ => 0.0,
        };
        blocs.push(Bloc { rang, longueur, direction: u, vitesse, acceleration: machine.acceleration * par_axe(u), entree });
    }

    // La machine doit pouvoir s'arrêter au bout de ce qu'elle connaît.
    let mut fenetre = 0.0;
    let mut sortie = 0.0;
    for i in (0..blocs.len()).rev() {
        fenetre += blocs[i].longueur;
        if let Some(b) = blocs.get(i + TAMPON) {
            fenetre -= b.longueur;
        }
        let a = 2.0 * blocs[i].acceleration;
        sortie = blocs[i].entree.min(sortie + a * blocs[i].longueur).min(a * fenetre.max(0.0));
        blocs[i].entree = sortie;
    }
    for i in 1..blocs.len() {
        let p = &blocs[i - 1];
        let atteinte = p.entree + 2.0 * p.acceleration * p.longueur;
        blocs[i].entree = blocs[i].entree.min(atteinte);
    }

    let mut temps = vec![0.0; l.mouvements.len()];
    for (i, b) in blocs.iter().enumerate() {
        temps[b.rang] = b.duree(blocs.get(i + 1).map_or(0.0, |s| s.entree));
    }
    let mut total = 0.0;
    for t in &mut temps {
        total += *t;
        *t = total;
    }
    temps
}

/// Carré de la vitesse admise entre deux directions (« junction deviation »).
fn virage(de: (f64, f64), vers: (f64, f64), machine: &Machine) -> f64 {
    let cos = -(de.0 * vers.0 + de.1 * vers.1);
    if cos > 0.999999 {
        return 0.0; // demi-tour
    }
    if cos < -0.999999 {
        return f64::INFINITY; // tout droit
    }
    let (dx, dy) = (vers.0 - de.0, vers.1 - de.1);
    let n = dx.hypot(dy);
    let sin = (0.5 * (1.0 - cos)).sqrt();
    machine.acceleration * par_axe((dx / n, dy / n)) * machine.ecart_jonction * sin / (1.0 - sin)
}

impl Bloc {
    /// Accélère, tient la vitesse, freine ; ou accélère et freine seulement.
    fn duree(&self, sortie2: f64) -> f64 {
        let (a, v, l) = (self.acceleration, self.vitesse, self.longueur);
        let (v0, v1) = (self.entree.sqrt(), sortie2.sqrt());
        let elan = (2.0 * v * v - self.entree - sortie2) / (2.0 * a);
        if elan <= l {
            (2.0 * v - v0 - v1) / a + (l - elan) / v
        } else {
            let pointe = (a * l + (self.entree + sortie2) / 2.0).sqrt();
            (2.0 * pointe - v0 - v1).max(0.0) / a
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lecteur::lire;
    use super::*;

    fn total(lignes: &[&str], m: &Machine) -> f64 {
        let l = lire(&lignes.iter().map(|l| l.to_string()).collect::<Vec<_>>());
        assert!(l.erreurs.is_empty());
        let t = instants(&l, m);
        assert_eq!(t.len(), l.mouvements.len());
        assert!(t.windows(2).all(|p| p[0] <= p[1]) && t.iter().all(|t| t.is_finite()));
        *t.last().unwrap()
    }

    fn proche(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-3, "{a} au lieu de {b}");
    }

    /// Valeurs calculées à la main, à 100 mm/s et 1000 mm/s².
    #[test]
    fn cas_calcules_a_la_main() {
        let m = Machine { vitesse_deplacement: 6000.0, acceleration: 1000.0, ..Machine::default() };
        // 5 mm d'élan, 90 mm à pleine vitesse, 5 mm de freinage.
        proche(total(&["G1 X100 F6000"], &m), 1.1);
        // Trop court pour atteindre 100 mm/s : 2·√(L/a).
        proche(total(&["G1 X1 F6000"], &m), 2.0 * (0.001f64).sqrt());
        // Tout droit : le découpage ne change rien.
        proche(total(&["G1 X50 F6000", "G1 X100"], &m), 1.1);
        // Demi-tour : arrêt complet entre les deux.
        proche(total(&["G1 X100 F6000", "G1 X0"], &m), 2.2);
        // Une commande M entre les deux : arrêt complet aussi.
        proche(total(&["G1 X50 F6000", "M5", "G1 X100"], &m), 1.2);
        // Diagonale : chaque axe a sa limite, le trajet va √2 fois plus vite.
        proche(total(&["G0 X100 Y100"], &m), 1.1);
        // F au-delà de la vitesse maximale : la machine plafonne.
        proche(total(&["G1 X100 F60000"], &m), 1.1);
    }

    #[test]
    fn angle_droit_entre_l_arret_et_la_ligne_droite() {
        let m = Machine { vitesse_deplacement: 6000.0, acceleration: 1000.0, ..Machine::default() };
        let angle = total(&["G1 X50 F6000", "G1 Y50"], &m);
        assert!(angle > 1.1 && angle < 1.2, "{angle}");
    }

    /// Des segments minuscules : 15 blocs d'avance ne suffisent plus.
    #[test]
    fn petits_segments_plus_lents() {
        let m = Machine { vitesse_deplacement: 6000.0, acceleration: 1000.0, ..Machine::default() };
        let lignes: Vec<String> = (1..=2000).map(|i| format!("G1 X{} F6000", i as f64 * 0.05)).collect();
        let t = total(&lignes.iter().map(String::as_str).collect::<Vec<_>>(), &m);
        // √(2·1000·15·0,05) = 38,7 mm/s au lieu de 100.
        assert!(t > 100.0 / 38.8 && t < 100.0 / 36.0, "{t}");
    }
}

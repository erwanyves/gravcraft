//! Simulateur GRBL minimal : relit un programme comme GRBL l'exécuterait.
//!
//! S est INCONNU au départ : un programme qui allume le laser sans poser S
//! hérite de la valeur laissée par la console, c'est un défaut. Toute ligne
//! sans mouvement qui laisse le laser allumé est un ARRÊT, où il brûle sur
//! place. Tout code hors du sous-ensemble lu est une erreur : on ne simule pas
//! ce qu'on ne sait pas lire.

use super::gcode::{Machine, TOLERANCE_ZONE};
use super::geometrie::{distance, Point};
use super::Message;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Laser {
    M3,
    M4,
    M5,
}

#[derive(Clone, Copy, Debug)]
pub struct Mouvement {
    /// G0 (vrai) ou G1.
    pub rapide: bool,
    pub de: Point,
    pub a: Point,
    pub s: Option<f64>,
    pub f: Option<f64>,
    pub laser: Laser,
    /// Numéro de ligne, à partir de 1.
    pub ligne: usize,
}

impl Mouvement {
    /// Le laser tire-t-il ? S inconnu : oui, par prudence. En G0, GRBL ne
    /// l'éteint que si son mode laser (`$32=1`) est actif.
    pub fn emet(&self, mode_laser_grbl: bool) -> bool {
        self.laser != Laser::M5 && self.s.is_none_or(|s| s > 0.0) && !(self.rapide && mode_laser_grbl)
    }
}

pub struct Lecture {
    pub mouvements: Vec<Mouvement>,
    /// (ligne, S, laser) des lignes sans mouvement, laser allumé.
    arrets: Vec<(usize, Option<f64>, Laser)>,
    pub erreurs: Vec<Message>,
    laser: Laser,
    air: bool,
    derniere: usize,
}

/// Lettres et nombres d'une ligne sans commentaire ; None si elle contient
/// autre chose.
fn mots(texte: &str) -> Option<Vec<(char, f64)>> {
    let t: Vec<char> = texte.chars().filter(|c| !c.is_whitespace()).collect();
    let mut r = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let lettre = t[i].to_ascii_uppercase();
        let debut = i + 1;
        i = debut;
        while i < t.len() && (t[i].is_ascii_digit() || matches!(t[i], '.' | '+' | '-')) {
            i += 1;
        }
        let valeur: f64 = t[debut..i].iter().collect::<String>().parse().ok()?;
        lettre.is_ascii_uppercase().then_some(())?;
        r.push((lettre, valeur));
    }
    Some(r)
}

fn sans_commentaire(brute: &str) -> String {
    let mut dedans = false;
    brute
        .split(';')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|&c| {
            let garde = !dedans && c != '(';
            dedans = (dedans || c == '(') && c != ')';
            garde
        })
        .collect()
}

pub fn lire(lignes: &[String]) -> Lecture {
    let mut l = Lecture {
        mouvements: vec![],
        arrets: vec![],
        erreurs: vec![],
        laser: Laser::M5,
        air: false,
        derniere: 0,
    };
    let (mut position, mut rapide, mut s, mut f) = ((0.0, 0.0), None, None, None);
    for (i, brute) in lignes.iter().enumerate() {
        let ligne = i + 1;
        let texte = sans_commentaire(brute);
        if texte.trim().is_empty() || texte.trim_start().starts_with('$') {
            continue;
        }
        l.derniere = ligne;
        let refus = || Message::new("commande_non_prise_en_charge").avec("ligne", ligne).avec("texte", brute);
        let Some(mots) = mots(&texte) else {
            l.erreurs.push(refus());
            continue;
        };
        let (mut x, mut y) = (None, None);
        for (lettre, v) in mots {
            // Dixièmes : G92.1 est un code distinct de G92.
            match (lettre, (v * 10.0).round() as i64) {
                ('G', 0) => rapide = Some(true),
                ('G', 10) => rapide = Some(false),
                ('G', 170 | 210 | 540 | 900 | 921 | 940) => {}
                ('M', 20 | 300) => {}
                ('M', 30) => l.laser = Laser::M3,
                ('M', 40) => l.laser = Laser::M4,
                ('M', 50) => l.laser = Laser::M5,
                ('M', 80) => l.air = true,
                ('M', 90) => l.air = false,
                ('S', _) => s = Some(v),
                ('F', _) => f = Some(v),
                ('X', _) => x = Some(v),
                ('Y', _) => y = Some(v),
                ('N', _) => {}
                _ => l.erreurs.push(refus()),
            }
        }
        if x.is_none() && y.is_none() {
            if l.laser != Laser::M5 {
                l.arrets.push((ligne, s, l.laser));
            }
            continue;
        }
        let Some(rapide) = rapide else {
            l.erreurs.push(refus());
            continue;
        };
        let a = (x.unwrap_or(position.0), y.unwrap_or(position.1));
        l.mouvements.push(Mouvement { rapide, de: position, a, s, f, laser: l.laser, ligne });
        position = a;
    }
    l
}

/// Défauts de sécurité : un par clé, avec la première ligne fautive et le
/// nombre d'occurrences.
pub fn controler(l: &Lecture, machine: &Machine, mode_laser_grbl: bool) -> Vec<Message> {
    let mut trouves: Vec<(&'static str, usize, usize)> = Vec::new();
    let mut noter = |cle, ligne| match trouves.iter_mut().find(|t| t.0 == cle) {
        Some(t) => t.2 += 1,
        None => trouves.push((cle, ligne, 1)),
    };
    for m in &l.mouvements {
        let tire = m.emet(mode_laser_grbl);
        if m.laser != Laser::M5 && m.s.is_none() {
            noter("controle_puissance_inconnue", m.ligne);
        }
        if m.rapide && tire {
            noter("controle_deplacement_tire", m.ligne);
        }
        if tire && m.s.is_some_and(|s| s > machine.s_max) {
            noter("controle_puissance_excessive", m.ligne);
        }
        if !m.rapide && tire && m.f.is_none() {
            noter("controle_avance_absente", m.ligne);
        }
        let ((x, y), t) = (m.a, TOLERANCE_ZONE);
        if x < -t || y < -t || x > machine.largeur + t || y > machine.hauteur + t {
            noter("controle_hors_zone", m.ligne);
        }
    }
    for &(ligne, s, laser) in &l.arrets {
        match s {
            None => noter("controle_puissance_inconnue", ligne),
            // En M4 avec $32=1, GRBL coupe le laser à l'arrêt.
            Some(s) if s > 0.0 && (!mode_laser_grbl || laser == Laser::M3) => {
                noter("controle_arret_tire", ligne)
            }
            _ => {}
        }
    }
    if l.laser != Laser::M5 {
        noter("controle_fin_laser_allume", l.derniere);
    }
    if l.air {
        noter("controle_fin_air_allume", l.derniere);
    }
    trouves
        .into_iter()
        .map(|(cle, ligne, n)| Message::new(cle).avec("ligne", ligne).avec("nombre", n))
        .collect()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Statistiques {
    /// mm.
    pub coupe: f64,
    /// mm.
    pub deplacement: f64,
    /// s, SANS accélérations, comme le noyau Python : borne basse. La durée
    /// montrée vient de `duree::instants`.
    pub duree: f64,
}

pub fn statistiques(l: &Lecture, machine: &Machine) -> Statistiques {
    let mut r = Statistiques::default();
    for m in &l.mouvements {
        let d = distance(m.de, m.a);
        if m.emet(true) {
            r.coupe += d;
        } else {
            r.deplacement += d;
        }
        let vitesse = match m.f {
            Some(f) if !m.rapide && f > 0.0 => f,
            _ => machine.vitesse_deplacement,
        };
        r.duree += d / (vitesse / 60.0);
    }
    r
}

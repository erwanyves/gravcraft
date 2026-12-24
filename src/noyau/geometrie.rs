//! Trajets 2D : mesures et chaînage. Un trajet est une liste de points en
//! millimètres ; un trajet fermé répète son premier point à la fin.

use std::collections::HashMap;

pub type Point = (f64, f64);
pub type Trajet = Vec<Point>;

/// Deux extrémités plus proches que cette distance (mm) sont un même sommet.
pub const TOLERANCE_JONCTION: f64 = 0.01;

pub fn distance(a: Point, b: Point) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

pub fn longueur(points: &[Point]) -> f64 {
    points.windows(2).map(|p| distance(p[0], p[1])).sum()
}

/// Le trajet revient à son départ et entoure quelque chose.
pub fn est_fermee(points: &[Point]) -> bool {
    points.len() >= 3 && distance(points[0], points[points.len() - 1]) <= TOLERANCE_JONCTION
}

/// Aire de Gauss : positive dans le sens trigonométrique.
pub fn aire_signee(points: &[Point]) -> f64 {
    points.windows(2).map(|p| p[0].0 * p[1].1 - p[1].0 * p[0].1).sum::<f64>() / 2.0
}

/// Lancer de rayon horizontal ; le polygone est un trajet fermé.
pub fn point_dans_polygone(p: Point, polygone: &[Point]) -> bool {
    let (x, y) = p;
    let mut dedans = false;
    for s in polygone.windows(2) {
        let ((x0, y0), (x1, y1)) = (s[0], s[1]);
        if (y0 > y) != (y1 > y) && x < x0 + (y - y0) * (x1 - x0) / (y1 - y0) {
            dedans = !dedans;
        }
    }
    dedans
}

/// Distance d'un point à une ligne brisée.
pub fn distance_au_trajet(p: Point, trajet: &[Point]) -> f64 {
    trajet
        .windows(2)
        .map(|s| {
            let (a, d) = (s[0], (s[1].0 - s[0].0, s[1].1 - s[0].1));
            let n2 = d.0 * d.0 + d.1 * d.1;
            let t = if n2 == 0.0 { 0.0 } else { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / n2).clamp(0.0, 1.0) };
            distance(p, (a.0 + t * d.0, a.1 + t * d.1))
        })
        .fold(f64::INFINITY, f64::min)
}

/// (xmin, ymin, xmax, ymax) de tous les points.
pub fn boite<'a>(trajets: impl IntoIterator<Item = &'a Trajet>) -> Option<(f64, f64, f64, f64)> {
    trajets.into_iter().flatten().fold(None, |b, &(x, y)| {
        Some(match b {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        })
    })
}

/// Nombre de points où se touchent les bouts de plusieurs trajets OUVERTS.
/// Après `chainer`, un tel point est une jonction : les contours qui y passent
/// ne sont pas fermés, et « intérieurs d'abord » ne peut pas les classer.
pub fn extremites_partagees(trajets: &[Trajet]) -> usize {
    let mut compte: HashMap<(i64, i64), usize> = HashMap::new();
    for t in trajets.iter().filter(|t| t.len() >= 2 && !est_fermee(t)) {
        for p in [t[0], t[t.len() - 1]] {
            let cle = |v: f64| (v / TOLERANCE_JONCTION).round_ties_even() as i64;
            *compte.entry((cle(p.0), cle(p.1))).or_default() += 1;
        }
    }
    compte.values().filter(|&&n| n >= 2).count()
}

/// Raboute les polylignes dont les extrémités coïncident.
///
/// On ne traverse qu'un sommet où se rejoignent EXACTEMENT deux bouts : une
/// jonction en T ou un mur commun arrête la chaîne. Chaque polyligne d'entrée
/// est employée une fois et une seule. Un trajet fermé finit exactement sur
/// son premier point.
pub fn chainer(polylignes: &[Trajet]) -> Vec<Trajet> {
    chainer_suivi(polylignes).into_iter().map(|c| c.0).collect()
}

/// Comme `chainer`, avec les rangs des polylignes qui composent chaque trajet.
pub fn chainer_suivi(polylignes: &[Trajet]) -> Vec<(Trajet, Vec<usize>)> {
    let (rangs, morceaux): (Vec<usize>, Vec<&Trajet>) = polylignes.iter().enumerate().filter(|(_, p)| p.len() >= 2).unzip();
    let tol = TOLERANCE_JONCTION;

    // 1. Sommets : chaque bout est rattaché au premier sommet connu à moins de
    //    `tol`, sinon il en crée un. Grille de pas `tol`, voisinage 3 × 3.
    let mut grille: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut sommets: Vec<Point> = Vec::new();
    let mut sommet_de = |p: Point| -> usize {
        let (gx, gy) = ((p.0 / tol).floor() as i64, (p.1 / tol).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(ks) = grille.get(&(gx + dx, gy + dy)) {
                    if let Some(&k) = ks.iter().find(|&&k| distance(sommets[k], p) <= tol) {
                        return k;
                    }
                }
            }
        }
        sommets.push(p);
        grille.entry((gx, gy)).or_default().push(sommets.len() - 1);
        sommets.len() - 1
    };
    let bouts: Vec<(usize, usize)> =
        morceaux.iter().map(|m| (sommet_de(m[0]), sommet_de(m[m.len() - 1]))).collect();
    let mut incidences: Vec<Vec<usize>> = vec![Vec::new(); sommets.len()];
    for (i, &(a, b)) in bouts.iter().enumerate() {
        incidences[a].push(i);
        incidences[b].push(i);
    }

    let mut utilise = vec![false; morceaux.len()];
    // Ajoute à `points` le morceau `i` parcouru depuis le sommet `depuis` ;
    // rend l'autre bout.
    let ajouter = |points: &mut Trajet, i: usize, depuis: usize| -> usize {
        let (a, b) = bouts[i];
        let fin = if a == depuis {
            points.extend(&morceaux[i][1..]);
            b
        } else {
            points.extend(morceaux[i].iter().rev().skip(1));
            a
        };
        *points.last_mut().unwrap() = sommets[fin];
        fin
    };
    let suivre = |i: usize, depuis: usize, utilise: &mut Vec<bool>| -> (Trajet, Vec<usize>) {
        utilise[i] = true;
        let mut membres = vec![rangs[i]];
        let mut points = vec![sommets[depuis]];
        let mut courant = ajouter(&mut points, i, depuis);
        while incidences[courant].len() == 2 && courant != depuis {
            let Some(&j) = incidences[courant].iter().find(|&&j| !utilise[j]) else { break };
            utilise[j] = true;
            membres.push(rangs[j]);
            courant = ajouter(&mut points, j, courant);
        }
        (points, membres)
    };

    let mut trajets = Vec::new();
    // 2. Chaînes ouvertes : elles partent d'un bout libre ou d'une jonction.
    for k in 0..sommets.len() {
        if incidences[k].len() != 2 {
            for &i in &incidences[k] {
                if !utilise[i] {
                    trajets.push(suivre(i, k, &mut utilise));
                }
            }
        }
    }
    // 3. Reste : des boucles dont tous les sommets sont de degré 2.
    for i in 0..morceaux.len() {
        if !utilise[i] {
            trajets.push(suivre(i, bouts[i].0, &mut utilise));
        }
    }
    trajets
}

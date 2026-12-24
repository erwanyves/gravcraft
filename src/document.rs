//! Le dessin ouvert. Ses formes ne sont pas éditables : on règle sa taille, son
//! orientation, sa position (coin bas gauche de son encombrement) et ses calques.

use crate::import::{importer_octets, lire_octets};
use crate::noyau::calques::{fusionner, Calque, Coupe};
use crate::noyau::gcode::{Trajets, TOLERANCE_ZONE};
use crate::noyau::geometrie::{aire_signee, boite, chainer, chainer_suivi, distance_au_trajet, est_fermee, point_dans_polygone, Point, Trajet};
use crate::noyau::Message;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// mm, sur le dessin à l'échelle.
const TOLERANCE: f64 = 0.01;

/// Ce qui change le dessin lui-même : échelle, puis miroir, puis rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forme {
    pub echelle: f64,
    /// Degrés, sens trigonométrique, de 0 à 360 exclu.
    pub rotation: f64,
    /// Gauche et droite échangées, avant la rotation.
    pub miroir: bool,
}

pub const ECHELLE: (f64, f64) = (1e-3, 100.0);

impl Default for Forme {
    fn default() -> Self {
        Forme { echelle: 1.0, rotation: 0.0, miroir: false }
    }
}

impl Forme {
    pub fn tournee(self, degres: f64) -> Self {
        // `rem_euclid` peut rendre 360 pour un angle négatif infime.
        let r = (self.rotation + degres).rem_euclid(360.0);
        Forme { rotation: if r >= 360.0 { 0.0 } else { r }, ..self }
    }

    /// Miroir du dessin tel qu'on le voit, déjà tourné.
    pub fn retournee(self, haut_bas: bool) -> Self {
        let r = Forme { rotation: 0.0, miroir: !self.miroir, ..self }.tournee(-self.rotation);
        if haut_bas { r.tournee(180.0) } else { r }
    }

    fn appliquer(&self, p: Point) -> Point {
        let x = if self.miroir { -p.0 } else { p.0 };
        // Quarts de tour exacts : ni cosinus de 6e-17, ni arrondi.
        let (c, s) = match self.rotation {
            0.0 => (1.0, 0.0),
            90.0 => (0.0, 1.0),
            180.0 => (-1.0, 0.0),
            270.0 => (0.0, -1.0),
            r => (r.to_radians().cos(), r.to_radians().sin()),
        };
        (x * c - p.1 * s, x * s + p.1 * c)
    }
}

/// Numéro de polyligne du fichier → couleur du calque où on l'a mise.
pub type Affectations = BTreeMap<usize, String>;

/// Ce qu'on sélectionne : les polylignes du fichier, de même couleur
/// d'origine, qui se touchent bout à bout.
#[derive(Clone, Debug, PartialEq)]
struct Contour {
    /// Triés ; le premier identifie le contour, à toutes les échelles.
    numeros: Vec<usize>,
    trajet: Trajet,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    /// Fichier du dessin ; il peut avoir disparu, `octets` suffit.
    pub chemin: PathBuf,
    /// Contenu du fichier, enregistré tel quel dans le projet.
    pub octets: Arc<[u8]>,
    /// Texte libre joint au projet.
    pub notes: String,
    pub unite_mm: f64,
    pub forme: Forme,
    pub sans_unite: bool,
    pub messages: Vec<Message>,
    pub calques: Vec<Calque>,
    pub position: (f64, f64),
    pub taille: (f64, f64),
    /// Coin bas gauche avant que `position` ne s'applique, dans le repère du
    /// fichier mis en forme : il situe le vrai centre d'une rotation.
    coin_fichier: Point,
    /// Contours changés de calque ; les autres gardent la couleur du fichier.
    pub affectations: Affectations,
    contours: Vec<Contour>,
    /// Couleur actuelle de chaque polyligne.
    couleurs: HashMap<usize, String>,
    /// Trajets, coin bas gauche de l'encombrement en (0, 0).
    locaux: Trajets,
}

impl Document {
    /// Calques neufs réglés à `defaut`, échelle 1, position du fichier. Un dessin qui sort de la
    /// zone est ramené au coin de l'origine, et on le DIT.
    pub fn ouvrir(chemin: &Path, zone: (f64, f64), defaut: &Coupe) -> Result<Self, Message> {
        let mut d = Self::charger(chemin, lire_octets(chemin)?.into(), Forme::default(), 1.0, Affectations::new(), &[], defaut)?;
        if !d.vide() && !d.dans_zone(zone) {
            let (x, y) = std::mem::take(&mut d.position);
            d.messages.push(Message::new("dessin_deplace").mm("x", x).mm("y", y));
        }
        Ok(d)
    }

    /// Recalcule les courbes à l'échelle voulue, sans toucher au disque.
    /// Calques, notes et position gardés. En cas d'échec, rien ne change.
    pub fn recharger(&mut self, echelle: f64, unite_mm: f64) -> Result<(), Message> {
        // Mêmes octets, mêmes couleurs : aucun calque neuf à régler.
        self.remplacer(self.octets.clone(), Forme { echelle, ..self.forme }, unite_mm, &Coupe::default())
    }

    /// Change la forme ; le point `ancre` de l'encombrement (0, 0 : bas gauche ;
    /// 1, 1 : haut droit) reste en place.
    pub fn transformer(&mut self, forme: Forme, ancre: Point) -> Result<(), Message> {
        let fixe = self.point(ancre);
        self.remplacer(self.octets.clone(), forme, self.unite_mm, &Coupe::default())?;
        self.poser(ancre, fixe);
        Ok(())
    }

    /// Fait tourner le dessin autour de ce point, fixe : au contraire de
    /// `transformer`, c'est le dessin qui tourne, pas son encombrement qui reste calé.
    pub fn pivoter(&mut self, degres: f64, centre: Point) -> Result<(), Message> {
        let vers = |d: &Self| (d.coin_fichier.0 - d.position.0, d.coin_fichier.1 - d.position.1);
        let avant = vers(self);
        let c = (centre.0 + avant.0, centre.1 + avant.1);
        let tourne = Forme::default().tournee(degres).appliquer(c);
        self.remplacer(self.octets.clone(), self.forme.tournee(degres), self.unite_mm, &Coupe::default())?;
        self.position =
            (centre.0 - tourne.0 + self.coin_fichier.0, centre.1 - tourne.1 + self.coin_fichier.1);
        Ok(())
    }

    /// Place, en mm, d'un point de l'encombrement.
    pub fn point(&self, ancre: Point) -> Point {
        (self.position.0 + ancre.0 * self.taille.0, self.position.1 + ancre.1 * self.taille.1)
    }

    /// Déplace le dessin pour que ce point de l'encombrement soit en `p`.
    pub fn poser(&mut self, ancre: Point, p: Point) {
        self.position = (p.0 - ancre.0 * self.taille.0, p.1 - ancre.1 * self.taille.1);
    }

    /// Relit le fichier du disque, qui a pu changer.
    pub fn relire(&mut self, defaut: &Coupe) -> Result<(), Message> {
        let octets: Arc<[u8]> = lire_octets(&self.chemin)?.into();
        // Dans un fichier modifié, les numéros peuvent désigner d'autres
        // contours : mieux vaut les couleurs du fichier qu'une fausse puissance.
        let perdues = octets != self.octets && !self.affectations.is_empty();
        let avant = self.affectations.clone();
        if perdues {
            self.affectations.clear();
        }
        let r = self.remplacer(octets, self.forme, self.unite_mm, defaut);
        if r.is_err() {
            self.affectations = avant;
        } else if perdues {
            self.messages.push(Message::new("affectations_perdues"));
        }
        r
    }

    /// Met ces contours dans le calque de cette couleur, créé au besoin.
    pub fn affecter(&mut self, contours: &BTreeSet<usize>, couleur: &str, defaut: &Coupe) -> Result<(), Message> {
        let avant = self.affectations.clone();
        for c in self.contours.iter().filter(|c| contours.contains(&c.numeros[0])) {
            self.affectations.extend(c.numeros.iter().map(|&n| (n, couleur.to_string())));
        }
        let r = self.remplacer(self.octets.clone(), self.forme, self.unite_mm, defaut);
        if r.is_err() {
            self.affectations = avant;
        }
        r
    }

    /// Change la couleur d'un calque, et de tout ce qu'il contient.
    pub fn recolorer(&mut self, ancienne: &str, nouvelle: &str) -> Result<(), Message> {
        let contours = self.contours_de(ancienne);
        let Some(i) = self.calques.iter().position(|c| c.couleur == ancienne) else { return Ok(()) };
        if self.calques.iter().any(|c| c.couleur == nouvelle) {
            return Ok(());
        }
        self.calques[i].couleur = nouvelle.to_string();
        let r = self.affecter(&contours, nouvelle, &Coupe::default());
        if r.is_err() {
            self.calques[i].couleur = ancienne.to_string();
        }
        r
    }

    /// Revient à ces affectations. `calques` : ceux d'alors. Leur ordre est
    /// repris, mais un calque qui existe toujours garde ses réglages actuels.
    pub fn reaffecter(&mut self, affectations: Affectations, calques: &[Calque]) -> Result<(), Message> {
        let actuel = |couleur: &str| self.calques.iter().find(|c| c.couleur == couleur);
        let mut voulus: Vec<Calque> = calques.iter().map(|c| actuel(&c.couleur).unwrap_or(c).clone()).collect();
        let neufs = self.calques.iter().filter(|c| calques.iter().all(|x| x.couleur != c.couleur));
        voulus.extend(neufs.cloned());
        let mut d = self.clone();
        (d.affectations, d.calques) = (affectations, voulus);
        d.remplacer(d.octets.clone(), d.forme, d.unite_mm, &Coupe::default())?;
        *self = d;
        Ok(())
    }

    pub fn contours_de(&self, couleur: &str) -> BTreeSet<usize> {
        let du_calque = |c: &&Contour| self.couleurs.get(&c.numeros[0]).is_some_and(|x| x == couleur);
        self.contours.iter().filter(du_calque).map(|c| c.numeros[0]).collect()
    }

    pub fn tous_les_contours(&self) -> BTreeSet<usize> {
        self.contours.iter().map(|c| c.numeros[0]).collect()
    }

    /// Contour sous le point : le plus proche à moins de `tolerance` (mm),
    /// sinon le plus petit contour fermé qui entoure le point.
    pub fn contour_sous(&self, p: Point, tolerance: f64) -> Option<usize> {
        let q = (p.0 - self.position.0, p.1 - self.position.1);
        let pres = self.contours.iter().map(|c| (distance_au_trajet(q, &c.trajet), c)).filter(|x| x.0 <= tolerance);
        let autour = self
            .contours
            .iter()
            .filter(|c| est_fermee(&c.trajet) && point_dans_polygone(q, &c.trajet))
            .map(|c| (aire_signee(&c.trajet).abs(), c));
        let premier = |a: Option<(f64, &Contour)>| a.map(|x| x.1.numeros[0]);
        premier(pres.min_by(|a, b| a.0.total_cmp(&b.0))).or(premier(autour.min_by(|a, b| a.0.total_cmp(&b.0))))
    }

    /// Contours entièrement dans le rectangle.
    pub fn contours_dans(&self, a: Point, b: Point) -> BTreeSet<usize> {
        let (dx, dy) = self.position;
        let dedans = |p: &Point| {
            let (x, y) = (p.0 + dx, p.1 + dy);
            a.0.min(b.0) <= x && x <= a.0.max(b.0) && a.1.min(b.1) <= y && y <= a.1.max(b.1)
        };
        self.contours.iter().filter(|c| c.trajet.iter().all(dedans)).map(|c| c.numeros[0]).collect()
    }

    /// Tracés de ces contours, à leur place.
    pub fn traces(&self, contours: &BTreeSet<usize>) -> Vec<Trajet> {
        let (dx, dy) = self.position;
        let choisis = self.contours.iter().filter(|c| contours.contains(&c.numeros[0]));
        choisis.map(|c| c.trajet.iter().map(|p| (p.0 + dx, p.1 + dy)).collect()).collect()
    }

    fn remplacer(&mut self, octets: Arc<[u8]>, forme: Forme, unite_mm: f64, defaut: &Coupe) -> Result<(), Message> {
        let mut d = Self::charger(&self.chemin, octets, forme, unite_mm, self.affectations.clone(), &self.calques, defaut)?;
        d.position = self.position;
        d.notes = std::mem::take(&mut self.notes);
        *self = d;
        Ok(())
    }

    /// `calques` : réglages à reprendre ; `defaut` : pour les couleurs neuves.
    pub fn charger(
        chemin: &Path,
        octets: Arc<[u8]>,
        forme: Forme,
        unite_mm: f64,
        affectations: Affectations,
        calques: &[Calque],
        defaut: &Coupe,
    ) -> Result<Self, Message> {
        let lu = importer_octets(chemin, &octets, TOLERANCE / forme.echelle, unite_mm)?;
        let mut ordre = Vec::new();
        let mut par_couleur: HashMap<String, Vec<Trajet>> = HashMap::new();
        let mut origine: BTreeMap<String, (Vec<Trajet>, Vec<usize>)> = BTreeMap::new();
        let mut couleurs = HashMap::new();
        for ((du_fichier, mut polylignes), numeros) in lu.traces.into_iter().zip(lu.numeros) {
            polylignes.iter_mut().flatten().for_each(|p| *p = forme.appliquer((p.0 * forme.echelle, p.1 * forme.echelle)));
            for (n, polyligne) in numeros.iter().zip(&polylignes) {
                let couleur = affectations.get(n).unwrap_or(&du_fichier);
                if !par_couleur.contains_key(couleur) {
                    ordre.push(couleur.clone());
                }
                par_couleur.entry(couleur.clone()).or_default().push(polyligne.clone());
                couleurs.insert(*n, couleur.clone());
            }
            let o = origine.entry(du_fichier).or_default();
            o.0.extend(polylignes);
            o.1.extend(numeros);
        }
        let mut contours: Vec<Contour> = Vec::new();
        for (polylignes, numeros) in origine.values() {
            for (trajet, rangs) in chainer_suivi(polylignes) {
                let mut numeros: Vec<usize> = rangs.iter().map(|&r| numeros[r]).collect();
                numeros.sort_unstable();
                contours.push(Contour { numeros, trajet });
            }
        }
        // Même couleur, bouts qui se touchent : un seul trajet.
        let mut locaux: Trajets = par_couleur.into_iter().map(|(c, p)| (c, chainer(&p))).collect();
        let (x0, y0, x1, y1) = boite(locaux.values().flatten()).unwrap_or_default();
        locaux.values_mut().flatten().flatten().for_each(|p| *p = (p.0 - x0, p.1 - y0));
        contours.iter_mut().flat_map(|c| &mut c.trajet).for_each(|p| *p = (p.0 - x0, p.1 - y0));
        Ok(Document {
            affectations,
            contours,
            couleurs,
            chemin: chemin.to_path_buf(),
            octets,
            notes: String::new(),
            unite_mm,
            forme,
            sans_unite: lu.sans_unite,
            messages: lu.messages,
            calques: fusionner(calques, &ordre, defaut),
            position: (x0, y0),
            coin_fichier: (x0, y0),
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

    /// Met ce point sur le même point de la zone : coin sur coin, centre sur centre.
    pub fn caler(&mut self, ancre: Point, zone: (f64, f64)) {
        self.poser(ancre, (ancre.0 * zone.0, ancre.1 * zone.1));
    }

    pub fn dans_zone(&self, zone: (f64, f64)) -> bool {
        let ((x, y), t) = (self.position, TOLERANCE_ZONE);
        x >= -t && y >= -t && x + self.taille.0 <= zone.0 + t && y + self.taille.1 <= zone.1 + t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plaque() -> Document {
        let c = Path::new(env!("CARGO_MANIFEST_DIR")).join("exemples/plaque.svg");
        Document::ouvrir(&c, (400.0, 400.0), &Coupe::default()).unwrap()
    }

    fn proche(a: Point, b: Point) {
        assert!((a.0 - b.0).abs() < 0.03 && (a.1 - b.1).abs() < 0.03, "{a:?} au lieu de {b:?}");
    }

    #[test]
    fn tourner_et_agrandir_autour_d_un_point() {
        let mut d = plaque();
        let depart = d.clone();
        let centre = d.point((0.5, 0.5));
        d.transformer(d.forme.tournee(90.0), (0.5, 0.5)).unwrap();
        proche(d.taille, (70.0, 110.0));
        proche(d.point((0.5, 0.5)), centre);
        // Quatre quarts de tour : exactement le dessin de départ.
        for _ in 0..3 {
            d.transformer(d.forme.tournee(90.0), (0.5, 0.5)).unwrap();
        }
        proche(d.position, depart.position);
        d.position = depart.position;
        assert_eq!(d, depart);
        // Coin haut droit fixe.
        let coin = d.point((1.0, 1.0));
        d.transformer(Forme { echelle: 2.0, ..d.forme }, (1.0, 1.0)).unwrap();
        proche(d.taille, (220.0, 140.0));
        proche(d.point((1.0, 1.0)), coin);
        d.caler((1.0, 0.0), (400.0, 300.0));
        proche(d.position, (180.0, 0.0));
        d.caler((0.5, 0.5), (400.0, 300.0));
        proche(d.position, (90.0, 80.0));
    }

    /// Chaque point tourne vraiment autour du centre demandé, même quand le
    /// dessin est déjà tourné, retourné, agrandi et déplacé.
    #[test]
    fn pivoter_autour_d_un_point() {
        for (rotation, miroir) in [(0.0, false), (25.0, true), (200.0, false)] {
            let mut d = plaque();
            d.transformer(Forme { echelle: 1.5, rotation, miroir }, (0.0, 1.0)).unwrap();
            d.position = (31.0, 17.0);
            // Un trou : petit, et loin du centre.
            let trou = *d.contours_de("#FF0000").iter().next_back().unwrap();
            let milieu = |d: &Document| {
                let (x0, y0, x1, y1) = boite(&d.traces(&[trou].into())).unwrap();
                ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
            };
            let (centre, avant) = (d.point((0.5, 0.5)), milieu(&d));
            d.pivoter(33.0, centre).unwrap();
            let r = Forme::default().tournee(33.0).appliquer((avant.0 - centre.0, avant.1 - centre.1));
            proche(milieu(&d), (centre.0 + r.0, centre.1 + r.1));
            d.pivoter(-33.0, centre).unwrap();
            proche(milieu(&d), avant);
        }
    }

    /// Le miroir se fait sur le dessin tel qu'on le voit, même tourné.
    #[test]
    fn miroirs() {
        for rotation in [0.0, 30.0, 90.0, 200.0] {
            let f = Forme { rotation, ..Forme::default() };
            let p = (3.0, 1.0);
            let (x, y) = f.appliquer(p);
            proche(f.retournee(false).appliquer(p), (-x, y));
            proche(f.retournee(true).appliquer(p), (x, -y));
            for haut_bas in [false, true] {
                let r = f.retournee(haut_bas).retournee(haut_bas);
                assert!((r.rotation - rotation).abs() < 1e-9 && r.miroir == f.miroir);
            }
        }
        assert_eq!(Forme::default().tournee(-1e-20).rotation, 0.0);
    }

    #[test]
    fn changer_un_contour_de_calque() {
        let mut d = plaque();
        let (rouge, bleu, vert) = ("#FF0000", "#0000FF", "#00A000");
        // Cadre et quatre trous rouges, cœur et vague bleus.
        assert_eq!((d.contours_de(rouge).len(), d.contours_de(bleu).len()), (5, 2));
        let total: f64 = d.trajets().values().flatten().map(|t| crate::noyau::geometrie::longueur(t)).sum();
        // Un clic au centre d'un trou prend le trou, pas le cadre qui l'entoure.
        let trou = d.contour_sous((14.0, 14.0), 0.5).unwrap();
        let cadre = d.contour_sous((5.0, 40.0), 0.5).unwrap();
        assert!(trou != cadre && d.contours_de(rouge).contains(&trou) && d.contour_sous((200.0, 200.0), 0.5).is_none());
        d.calques.iter_mut().find(|c| c.couleur == bleu).unwrap().vitesse = 321.0;
        d.affecter(&[trou].into(), bleu, &Coupe::default()).unwrap();
        assert_eq!((d.contours_de(rouge).len(), d.contours_de(bleu).len()), (4, 3));
        // Il est dans les trajets coupés avec les réglages du bleu, et rien ne s'est perdu.
        assert_eq!((d.trajets()[rouge].len(), d.trajets()[bleu].len()), (4, 3));
        let apres: f64 = d.trajets().values().flatten().map(|t| crate::noyau::geometrie::longueur(t)).sum();
        assert!((total - apres).abs() < 1e-9);
        // Le même contour reste désigné à toutes les tailles.
        for echelle in [0.01, 0.37, 1.0, 30.0, 1.0] {
            d.transformer(Forme { echelle, rotation: 45.0, miroir: true }, (0.0, 0.0)).unwrap();
            assert!(d.contours_de(bleu).contains(&trou) && d.contours_de(bleu).len() == 3, "{echelle}");
        }
        // Calque neuf : créé avec les réglages voulus, à la suite.
        let coupe = Coupe { vitesse: 77.0, ..Coupe::default() };
        d.affecter(&d.contours_de(rouge), vert, &coupe).unwrap();
        assert_eq!(d.calques.iter().map(|c| (c.couleur.as_str(), c.present)).collect::<Vec<_>>(), [(bleu, true), (rouge, false), (vert, true)]);
        assert_eq!((d.calques[2].vitesse, d.calques[0].vitesse), (77.0, 321.0));
    }

    #[test]
    fn recolorer_puis_revenir_garde_les_reglages() {
        let mut d = plaque();
        d.calques[0].vitesse = 250.0;
        let (avant, calques) = (d.affectations.clone(), d.calques.clone());
        d.recolorer("#0000FF", "#FF0000").unwrap(); // déjà prise : refusé
        assert_eq!(d.calques, calques);
        d.recolorer("#0000FF", "#8000FF").unwrap();
        assert_eq!((d.calques[0].couleur.as_str(), d.calques[0].vitesse, d.calques.len()), ("#8000FF", 250.0, 2));
        d.calques[1].vitesse = 99.0;
        d.reaffecter(avant, &calques).unwrap();
        assert_eq!((d.calques[0].couleur.as_str(), d.calques[0].vitesse, d.calques[1].vitesse), ("#0000FF", 250.0, 99.0));
        assert!(d.calques[0].present && !d.calques[2].present);
    }

    /// Le fichier a changé : ses numéros ne valent plus rien.
    #[test]
    fn fichier_modifie_oublie_les_affectations() {
        let c = std::env::temp_dir().join(format!("gravcraft-relire-{}.svg", std::process::id()));
        let texte = std::fs::read_to_string(plaque().chemin).unwrap();
        std::fs::write(&c, &texte).unwrap();
        let mut d = Document::ouvrir(&c, (400.0, 400.0), &Coupe::default()).unwrap();
        d.affecter(&d.contours_de("#FF0000"), "#0000FF", &Coupe::default()).unwrap();
        d.relire(&Coupe::default()).unwrap();
        assert!(d.contours_de("#FF0000").is_empty() && d.messages.is_empty());
        std::fs::write(&c, texte + "<!-- -->").unwrap();
        d.relire(&Coupe::default()).unwrap();
        assert_eq!((d.contours_de("#FF0000").len(), d.messages.last().unwrap().cle), (5, "affectations_perdues"));
        std::fs::remove_file(c).unwrap();
    }
}

//! Fenêtre principale.

use crate::accueil::{self, Accueil};
use crate::document::{Affectations, Document, Forme, ECHELLE};
use crate::i18n::{duree, francais, remplir, texte, tr};
use crate::import::{self, EXTENSIONS};
use crate::maj;
use crate::matieres::{self, Matiere};
use crate::noyau::calques::{couleur_libre, Calque, Coupe, PALETTE, PASSES, PUISSANCE, VITESSE};
use crate::noyau::gcode::{Machine, Mode, Trajets};
use crate::noyau::programme::{produire, Programme};
use crate::noyau::Message;
use crate::projet;
use crate::reglages::{self, Reglages, Theme};
use crate::noyau::geometrie::Point;
use crate::vue::{clair, couleur, Cadre, Contenu, Geste, Parcours, Vue};
use eframe::egui::{self, Color32, DragValue, Key, KeyboardShortcut, Modifiers, RichText};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HISTORIQUE: &str = include_str!("../historique.txt");
const UNITES: [(&str, f64); 4] = [("unite_mm", 1.0), ("unite_cm", 10.0), ("unite_m", 1000.0), ("unite_in", 25.4)];

/// Vitesses de lecture du parcours.
const LECTURES: [f64; 6] = [1.0, 2.0, 5.0, 10.0, 50.0, 200.0];
/// Écart entre deux copies de secours d'un travail modifié.
const SECOURS: Duration = Duration::from_secs(30);

/// Tout ce dont dépend un programme. Un résultat dont l'état n'est plus
/// l'état courant est périmé : jamais montré, jamais exporté.
#[derive(Clone, PartialEq)]
struct Etat {
    lecture: u64,
    position: (f64, f64),
    calques: Vec<Calque>,
    machine: Machine,
}

struct Resultat {
    etat: Etat,
    programme: Programme,
    parcours: Parcours,
}

#[derive(Clone, Copy, PartialEq)]
enum Suite {
    Montrer,
    Exporter,
}

/// Boîte de fichier demandée, ouverte une fois l'image dessinée.
#[derive(Clone, Copy, PartialEq)]
enum Choix {
    Ouvrir,
    Exporter,
    EnregistrerSous,
    ImporterMatieres,
    ExporterMatieres,
}

/// Ce qui abandonnerait un travail modifié : on propose d'abord de l'enregistrer.
#[derive(Clone, Debug, PartialEq)]
enum Action {
    /// Montrer la boîte d'ouverture.
    Choisir,
    Ouvrir(PathBuf),
    Fermer,
}

/// Ce qu'un projet enregistre : comparé pour savoir si le travail est modifié.
#[derive(Clone, PartialEq)]
struct Instantane {
    octets: Arc<[u8]>,
    unite_mm: f64,
    forme: Forme,
    position: (f64, f64),
    calques: Vec<Calque>,
    affectations: Affectations,
    notes: String,
    /// Pour un projet seulement : la machine d'un simple dessin est un réglage
    /// de l'application, gardé sans rien demander.
    machine: Option<Machine>,
}

/// Placement et affectations du dessin, à un moment où rien ne bougeait.
#[derive(Clone)]
struct Pose {
    forme: Forme,
    position: Point,
    affectations: Affectations,
    calques: Vec<Calque>,
}

impl Pose {
    fn de(d: &Document) -> Self {
        Pose { forme: d.forme, position: d.position, affectations: d.affectations.clone(), calques: d.calques.clone() }
    }

    fn vaut(&self, d: &Document) -> bool {
        self.forme == d.forme && self.position == d.position && self.affectations == d.affectations
    }
}

/// Demande avant une suppression.
#[derive(Clone, Copy, PartialEq)]
enum Suppression {
    Machine,
    Matiere(usize),
}

struct Calcul {
    etat: Etat,
    suite: Suite,
    fin: Receiver<Result<(Programme, Parcours), Vec<Message>>>,
}

enum Maj {
    Rien,
    /// `demandee` : par le bouton, qui dit toujours ce qu'il a trouvé.
    Recherche { demandee: bool, fin: Receiver<Result<Option<maj::Disponible>, String>> },
    /// Réponse au bouton, montrée à côté de lui.
    Reponse(String),
    Proposee(maj::Disponible),
    Installation(Receiver<Result<(), String>>),
    Bilan(String),
}

impl Maj {
    fn chercher(ctx: &egui::Context, demandee: bool) -> Self {
        let (tx, fin) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(maj::chercher());
            ctx.request_repaint();
        });
        Maj::Recherche { demandee, fin }
    }
}

pub struct App {
    chemin_reglages: PathBuf,
    reglages: Reglages,
    enregistres: Reglages,
    avis: Vec<Message>,
    document: Option<Document>,
    /// Fichier du projet ouvert ; None pour un dessin jamais enregistré.
    projet: Option<PathBuf>,
    /// Travail tel qu'il est sur le disque.
    enregistre: Option<Instantane>,
    /// Travail tel qu'il est dans la copie de secours, et quand.
    secouru: Option<Instantane>,
    secours_le: Instant,
    chemin_secours: PathBuf,
    /// Copies laissées par une séance interrompue.
    a_recuperer: Vec<PathBuf>,
    /// Action retenue le temps de demander s'il faut enregistrer.
    attente: Option<Action>,
    /// Action à faire une fois le projet enregistré.
    apres: Option<Action>,
    titre: String,
    chemin_matieres: PathBuf,
    matieres: Vec<Matiere>,
    matieres_enregistrees: Vec<Matiere>,
    voir_matieres: bool,
    supprimer: Option<Suppression>,
    copie: Option<Coupe>,
    /// Change à chaque lecture de fichier.
    lecture: u64,
    /// Trajets en place, et la position pour laquelle ils valent.
    dessin: (Trajets, u64, (f64, f64)),
    /// Forme affichée, appliquée une fois la saisie finie.
    saisie: Forme,
    /// Point du dessin que donnent X et Y, et qui reste fixe quand on change
    /// la taille : (0, 0) en bas à gauche, (1, 1) en haut à droite.
    ancre: Point,
    /// Position au début du déplacement à la souris.
    saisi_en: Option<Point>,
    /// Placement au dernier repos, et ceux d'avant, pour « Annuler ».
    pose: Option<Pose>,
    annulations: Vec<Pose>,
    /// Contours choisis dans le dessin.
    choisis: BTreeSet<usize>,
    vue: Vue,
    resultat: Option<Resultat>,
    calcul: Option<Calcul>,
    perime: bool,
    /// Instant montré du parcours (s).
    curseur: f64,
    joue: bool,
    allure: f64,
    deplacements: bool,
    /// Refus du dernier calcul, tant que rien n'a changé.
    refus: Vec<String>,
    boite: Option<(String, Vec<String>)>,
    a_propos: bool,
    choix: Option<Choix>,
    /// La fermeture a été acceptée : ne plus rien demander.
    adieu: bool,
    fermeture: bool,
    icone: egui::TextureHandle,
    accueil: Option<Accueil>,
    maj: Maj,
}

impl App {
    pub fn new(ctx: &egui::Context, chemin_reglages: PathBuf, ouvrir: Option<PathBuf>) -> Self {
        ctx.all_styles_mut(|s| s.spacing.item_spacing.y = 6.0);
        let (reglages, avis) = reglages::lire(&chemin_reglages);
        let dossier = chemin_reglages.parent().unwrap_or(Path::new("."));
        let chemin_matieres = dossier.join("matieres.json");
        let (matieres, avis_matieres) = matieres::lire(&chemin_matieres);
        let maj = if reglages.chercher_maj && maj::possible() {
            Maj::chercher(ctx, false)
        } else {
            Maj::Rien
        };
        let mut app = App {
            projet: None,
            enregistre: None,
            secouru: None,
            secours_le: Instant::now(),
            chemin_secours: dossier.join(format!("secours-{}.{}", std::process::id(), projet::EXTENSION)),
            a_recuperer: secours_laisses(dossier),
            attente: None,
            apres: None,
            titre: String::new(),
            chemin_matieres,
            matieres_enregistrees: matieres.clone(),
            matieres,
            voir_matieres: false,
            supprimer: None,
            copie: None,
            chemin_reglages,
            enregistres: reglages.clone(),
            reglages,
            avis: avis.into_iter().chain(avis_matieres).collect(),
            document: None,
            lecture: 0,
            dessin: Default::default(),
            saisie: Forme::default(),
            ancre: (0.0, 0.0),
            saisi_en: None,
            pose: None,
            annulations: vec![],
            choisis: BTreeSet::new(),
            vue: Vue::default(),
            resultat: None,
            calcul: None,
            perime: false,
            curseur: 0.0,
            joue: false,
            allure: 10.0,
            deplacements: true,
            refus: vec![],
            boite: None,
            a_propos: false,
            choix: None,
            adieu: false,
            fermeture: false,
            icone: accueil::image(ctx, "icone", include_bytes!("../assets/gravcraft.png")),
            accueil: None,
            maj,
        };
        if let Some(c) = ouvrir {
            app.ouvrir(&c);
        }
        app
    }

    /// Montre l'écran d'accueil, sauf si les réglages l'interdisent.
    pub fn accueillir(&mut self, ctx: &egui::Context) {
        if self.reglages.accueil {
            self.accueil = Some(Accueil::new(ctx));
        }
    }

    fn zone(&self) -> (f64, f64) {
        (self.reglages.machine.largeur, self.reglages.machine.hauteur)
    }

    fn etat(&self) -> Option<Etat> {
        self.document.as_ref().map(|d| Etat {
            lecture: self.lecture,
            position: d.position,
            calques: d.calques.iter().map(|c| Calque { nom: String::new(), ..c.clone() }).collect(),
            // Renommer la machine ne périme pas un parcours.
            machine: Machine { nom: String::new(), ..self.reglages.machine.clone() },
        })
    }

    // ------------------------------------------------------------- fichiers
    fn ouvrir(&mut self, chemin: &Path) {
        let r = if projet::est_projet(chemin) { self.ouvrir_projet(chemin) } else { self.ouvrir_dessin(chemin) };
        match r {
            Ok(()) => {
                self.reglages.noter_recent(chemin);
                if let Some(p) = chemin.parent() {
                    self.reglages.dossier = p.to_string_lossy().into_owned();
                }
            }
            Err(m) => self.boite = Some((tr("import_refuse").into(), vec![texte(&m)])),
        }
    }

    fn ouvrir_dessin(&mut self, chemin: &Path) -> Result<(), Message> {
        self.document = Some(Document::ouvrir(chemin, self.zone(), &self.reglages.coupe_defaut)?);
        self.projet = None;
        self.oublier_placements();
        self.lu();
        self.enregistre = self.instantane();
        Ok(())
    }

    fn ouvrir_projet(&mut self, chemin: &Path) -> Result<(), Message> {
        let p = projet::lire(chemin)?;
        self.adopter(p, chemin);
        self.projet = Some(chemin.to_path_buf());
        self.enregistre = self.instantane();
        Ok(())
    }

    /// Le travail perdu revient MODIFIÉ, rattaché à son projet d'origine.
    fn recuperer(&mut self, chemin: &Path) {
        match projet::lire(chemin) {
            Ok(p) => {
                let origine = p.origine.clone();
                self.adopter(p, origine.as_deref().unwrap_or(chemin));
                self.projet = origine;
                self.enregistre = None;
                // La copie d'origine ne part qu'une fois la nôtre écrite.
                self.secourir();
                if self.secouru.is_some() {
                    self.oublier_secours(chemin);
                }
            }
            Err(m) => self.boite = Some((tr("import_refuse").into(), vec![texte(&m)])),
        }
    }

    fn adopter(&mut self, mut p: projet::Projet, chemin: &Path) {
        let nom = if p.machine.nom.is_empty() {
            chemin.file_stem().unwrap_or_default().to_string_lossy().into_owned()
        } else {
            remplir(tr("machine_du_projet"), &[("nom", p.machine.nom.clone())])
        };
        if self.reglages.adopter_machine(&p.machine, &nom) {
            p.document.messages.push(Message::new("machine_ajoutee").avec("nom", nom));
        }
        self.document = Some(p.document);
        self.oublier_placements();
        self.lu();
    }

    fn oublier_placements(&mut self) {
        self.annulations.clear();
        self.choisis.clear();
        self.pose = self.document.as_ref().map(Pose::de);
    }

    /// Souris relâchée, saisie finie : le placement d'avant devient annulable.
    fn retenir_placement(&mut self) {
        let Some(d) = &self.document else { return };
        match &mut self.pose {
            // Les réglages suivent, sans compter comme un placement.
            Some(p) if p.vaut(d) => {
                if p.calques != d.calques {
                    p.calques = d.calques.clone();
                }
            }
            p => self.annulations.extend(p.replace(Pose::de(d))),
        }
    }

    fn annuler_placement(&mut self) {
        self.retenir_placement();
        let Some(p) = self.annulations.pop() else { return };
        self.transformer(p.forme);
        let Some(d) = &mut self.document else { return };
        if d.affectations != p.affectations {
            let r = d.reaffecter(p.affectations, &p.calques);
            self.apres_lecture(r);
        }
        let Some(d) = &mut self.document else { return };
        d.position = p.position;
        self.pose = Some(Pose::de(d));
    }

    /// Met les contours choisis dans un calque, créé s'il n'existe pas.
    fn affecter(&mut self, couleur: &str) {
        let Some(d) = &mut self.document else { return };
        let r = d.affecter(&self.choisis, couleur, &self.reglages.coupe_defaut);
        self.apres_lecture(r);
        self.choisis.clear();
    }

    /// Change la taille ou l'orientation autour du point de référence.
    fn transformer(&mut self, forme: Forme) {
        self.transformer_autour(forme, self.ancre);
    }

    fn transformer_autour(&mut self, mut forme: Forme, ancre: Point) {
        let Some(d) = &mut self.document else { return };
        forme.echelle = forme.echelle.clamp(ECHELLE.0, ECHELLE.1);
        if forme != d.forme {
            let r = d.transformer(forme, ancre);
            self.apres_lecture(r);
        }
        self.saisie = self.document.as_ref().map_or(forme, |d| d.forme);
    }

    fn suivre_souris(&mut self, geste: Option<Geste>) {
        let Some(d) = &mut self.document else { return };
        match geste {
            Some(Geste::Deplacer(e)) => {
                let de = *self.saisi_en.get_or_insert(d.position);
                d.position = (de.0 + e.0, de.1 + e.1);
            }
            Some(Geste::Agrandir { ancre, facteur }) => {
                let forme = Forme { echelle: d.forme.echelle * facteur, ..d.forme };
                self.transformer_autour(forme, ancre);
                self.saisi_en = None;
            }
            Some(Geste::Pivoter(degres)) => {
                let r = d.pivoter(degres, d.point((0.5, 0.5)));
                self.apres_lecture(r);
                self.saisi_en = None;
            }
            Some(Geste::Choisir { en, portee, ajouter }) => {
                let c = d.contour_sous(en, portee);
                if !ajouter {
                    self.choisis.clear();
                }
                // Avec Maj, un second clic retire le contour.
                if let Some(c) = c.filter(|c| !self.choisis.remove(c)) {
                    self.choisis.insert(c);
                }
            }
            Some(Geste::Entourer(a, b)) => self.choisis.extend(d.contours_dans(a, b)),
            None => self.saisi_en = None,
        }
    }

    /// Flèches : 1 mm ; avec Maj : 10 mm ; avec Ctrl : 0,1 mm.
    fn suivre_clavier(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.document else { return };
        let mut annuler = false;
        ctx.input_mut(|i| {
            let pas = if i.modifiers.shift { 10.0 } else if i.modifiers.command { 0.1 } else { 1.0 };
            for (cle, dx, dy) in [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowDown, 0.0, -1.0), (Key::ArrowUp, 0.0, 1.0)] {
                let n = i.count_and_consume_key(i.modifiers, cle) as f64;
                d.position = (d.position.0 + n * dx * pas, d.position.1 + n * dy * pas);
            }
            annuler = i.consume_key(Modifiers::COMMAND, Key::Z);
            if i.consume_key(Modifiers::COMMAND, Key::A) {
                self.choisis = d.tous_les_contours();
            }
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                self.choisis.clear();
            }
        });
        if annuler {
            self.annuler_placement();
        }
    }

    fn oublier_secours(&mut self, chemin: &Path) {
        let _ = std::fs::remove_file(chemin);
        self.a_recuperer.retain(|c| c != chemin);
    }

    fn instantane(&self) -> Option<Instantane> {
        self.document.as_ref().map(|d| Instantane {
            octets: d.octets.clone(),
            unite_mm: d.unite_mm,
            forme: d.forme,
            position: d.position,
            calques: d.calques.clone(),
            affectations: d.affectations.clone(),
            notes: d.notes.clone(),
            machine: self.projet.as_ref().map(|_| self.reglages.machine.clone()),
        })
    }

    fn modifie(&self) -> bool {
        self.document.is_some() && self.instantane() != self.enregistre
    }

    /// Fait l'action, ou demande d'abord quoi faire du travail modifié.
    fn demander(&mut self, action: Action, ctx: &egui::Context) {
        if self.modifie() {
            self.accueil = None;
            self.attente = Some(action);
        } else {
            self.agir(action, ctx);
        }
    }

    fn agir(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Choisir => self.choix = Some(Choix::Ouvrir),
            Action::Ouvrir(c) => self.ouvrir(&c),
            Action::Fermer => {
                self.adieu = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn enregistrer(&mut self, ctx: &egui::Context) {
        match self.projet.clone() {
            Some(c) => self.enregistrer_sous(&c, ctx),
            None => self.choix = Some(Choix::EnregistrerSous),
        }
    }

    fn enregistrer_sous(&mut self, chemin: &Path, ctx: &egui::Context) {
        let apres = self.apres.take();
        let Some(d) = &self.document else { return };
        match projet::ecrire(chemin, d, &self.reglages.machine, None) {
            Ok(()) => {
                self.projet = Some(chemin.to_path_buf());
                self.enregistre = self.instantane();
                self.reglages.noter_recent(chemin);
                if let Some(a) = apres {
                    self.agir(a, ctx);
                }
            }
            Err(e) => {
                let detail = remplir(tr("export_echec"), &[("chemin", chemin.display().to_string()), ("erreur", e.to_string())]);
                self.boite = Some((tr("projet_non_enregistre").into(), vec![detail]));
            }
        }
    }

    fn demander_enregistrement(&mut self, fenetre: &eframe::Frame, ctx: &egui::Context) {
        let Some(d) = &self.document else { return };
        let defaut = self.projet.clone().unwrap_or_else(|| d.chemin.with_extension(projet::EXTENSION));
        let boite = self.boite_fichier(fenetre, "enregistrer_titre", &defaut).add_filter("GravCraft", &[projet::EXTENSION]);
        match boite.save_file() {
            Some(c) => {
                // Sans l'extension, le projet ne se rouvrirait pas.
                let c = if projet::est_projet(&c) { c } else { ajouter_extension(&c, projet::EXTENSION) };
                self.enregistrer_sous(&c, ctx);
            }
            None => self.apres = None,
        }
    }

    /// Copie de secours du travail en cours.
    fn secourir(&mut self) {
        let Some(d) = &self.document else { return };
        self.secours_le = Instant::now();
        // Un échec (disque plein) sera retenté, sans gêner le travail.
        if projet::ecrire(&self.chemin_secours, d, &self.reglages.machine, self.projet.as_deref()).is_ok() {
            self.secouru = self.instantane();
        }
    }

    fn entretenir_secours(&mut self, ctx: &egui::Context) {
        if !self.modifie() {
            if self.secouru.take().is_some() {
                let _ = std::fs::remove_file(&self.chemin_secours);
            }
        } else if self.secouru != self.instantane() {
            match SECOURS.checked_sub(self.secours_le.elapsed()) {
                Some(reste) => ctx.request_repaint_after(reste),
                None => self.secourir(),
            }
        }
    }

    fn recharger(&mut self, unite_mm: Option<f64>) {
        let Some(d) = &mut self.document else { return };
        let unite = unite_mm.unwrap_or(d.unite_mm);
        let r = d.recharger(self.saisie.echelle, unite);
        self.apres_lecture(r);
    }

    /// Relit le fichier du dessin sur le disque.
    fn relire(&mut self) {
        let Some(d) = &mut self.document else { return };
        let r = d.relire(&self.reglages.coupe_defaut);
        self.choisis.clear();
        self.apres_lecture(r);
    }

    fn apres_lecture(&mut self, r: Result<(), Message>) {
        match r {
            Ok(()) => self.lu(),
            Err(m) => {
                self.saisie = self.document.as_ref().map_or(Forme::default(), |d| d.forme);
                self.boite = Some((tr("import_refuse").into(), vec![texte(&m)]));
            }
        }
    }

    fn lu(&mut self) {
        self.lecture += 1;
        self.saisie = self.document.as_ref().map_or(Forme::default(), |d| d.forme);
        self.resultat = None;
        self.perime = false;
        self.refus.clear();
    }

    /// Les boîtes sont rattachées à la fenêtre : sans cela, Windows peut les
    /// cacher derrière elle, et l'application paraît bloquée.
    fn choisir_fichier(&mut self, choix: Choix, fenetre: &eframe::Frame, ctx: &egui::Context) {
        match choix {
            Choix::Ouvrir => self.demander_ouverture(fenetre),
            Choix::Exporter => self.demander_export(fenetre),
            Choix::EnregistrerSous => self.demander_enregistrement(fenetre, ctx),
            Choix::ImporterMatieres => {
                let d = self.boite_fichier(fenetre, "matieres_importer", Path::new("")).add_filter("JSON", &["json"]);
                if let Some(c) = d.pick_file() {
                    self.importer_matieres(&c);
                }
            }
            Choix::ExporterMatieres => {
                let defaut = Path::new(&self.reglages.dossier).join("matieres.json");
                let d = self.boite_fichier(fenetre, "matieres_exporter", &defaut).add_filter("JSON", &["json"]);
                if let Some(c) = d.save_file() {
                    if let Err(e) = matieres::ecrire(&c, &self.matieres) {
                        self.boite = Some((tr("matieres_non_ecrites").into(), vec![e.to_string()]));
                    }
                }
            }
        }
    }

    /// Boîte au dossier et au nom proposés ; à défaut, au dernier dossier.
    fn boite_fichier(&self, fenetre: &eframe::Frame, titre: &str, defaut: &Path) -> rfd::FileDialog {
        let mut d = rfd::FileDialog::new().set_parent(fenetre).set_title(tr(titre));
        if let Some(nom) = defaut.file_name() {
            d = d.set_file_name(nom.to_string_lossy());
        }
        let dossier = defaut.parent().filter(|p| p.is_dir()).unwrap_or(Path::new(&self.reglages.dossier));
        if dossier.is_dir() {
            d = d.set_directory(dossier);
        }
        d
    }

    fn importer_matieres(&mut self, chemin: &Path) {
        self.boite = Some(match matieres::importer(chemin) {
            Ok(m) => {
                let n = matieres::fusionner(&mut self.matieres, m);
                (remplir(tr("matieres_importees"), &[("nombre", n.to_string())]), vec![])
            }
            Err(e) => (tr("import_refuse").into(), vec![e]),
        });
    }

    fn demander_ouverture(&mut self, fenetre: &eframe::Frame) {
        let tout: Vec<&str> = EXTENSIONS.into_iter().chain([projet::EXTENSION]).collect();
        let d = self
            .boite_fichier(fenetre, "ouvrir_titre", Path::new(""))
            .add_filter("GravCraft, SVG, DXF", &tout)
            .add_filter("GravCraft", &[projet::EXTENSION])
            .add_filter("SVG, DXF", &EXTENSIONS);
        if let Some(c) = d.pick_file() {
            self.ouvrir(&c);
        }
    }

    // ------------------------------------------------------------- parcours
    /// Produit et contrôle le programme dans un autre fil.
    fn calculer(&mut self, ctx: &egui::Context, suite: Suite) {
        if self.calcul.is_some() {
            return;
        }
        // Taille tapée mais pas encore appliquée (raccourci clavier).
        self.transformer(self.saisie);
        let Some(etat) = self.etat().filter(|_| !self.document.as_ref().unwrap().vide()) else { return };
        if self.resultat.as_ref().is_some_and(|r| r.etat == etat) {
            self.fini(suite);
            return;
        }
        let trajets = self.document.as_ref().unwrap().trajets();
        let (tx, fin) = channel();
        let (e, ctx) = (etat.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = produire(&e.calques, &trajets, &e.machine).map(|p| {
                let parcours = Parcours::new(&p);
                (p, parcours)
            });
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.calcul = Some(Calcul { etat, suite, fin });
    }

    fn relever_calcul(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(c) = &self.calcul else { return };
        let recu = match c.fin.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                // Le fil de calcul a paniqué : aucun programme n'en sort.
                Err(vec![Message::new("erreur_interne").avec("erreur", "calcul interrompu")])
            }
            Ok(r) => r,
        };
        let Calcul { etat, suite, .. } = self.calcul.take().unwrap();
        if self.etat().as_ref() != Some(&etat) {
            self.perime = true;
            return;
        }
        match recu {
            Ok((programme, parcours)) => {
                self.resultat = Some(Resultat { etat, programme, parcours });
                self.refus.clear();
                self.perime = false;
                self.fini(suite);
            }
            Err(erreurs) => {
                self.refus = erreurs.iter().map(texte).collect();
                let titre = if suite == Suite::Exporter { "export_refuse" } else { "calcul_refuse" };
                self.boite = Some((tr(titre).into(), self.refus.clone()));
            }
        }
    }

    fn fini(&mut self, suite: Suite) {
        self.curseur = self.resultat.as_ref().map_or(0.0, |r| r.programme.duree());
        self.joue = false;
        if suite == Suite::Exporter {
            self.choix = Some(Choix::Exporter);
        }
    }

    fn demander_export(&mut self, fenetre: &eframe::Frame) {
        let Some(defaut) = self.projet.as_ref().or(self.document.as_ref().map(|d| &d.chemin)).map(|c| c.with_extension("gc")) else {
            return;
        };
        let d = self.boite_fichier(fenetre, "export_titre", &defaut).add_filter("G-code", &["gc", "gcode", "nc"]);
        if let Some(chemin) = d.save_file() {
            self.exporter(&chemin);
        }
    }

    /// Croix, Alt+F4 ou Quitter. Vrai : on ferme. Faux : on demande d'abord.
    /// Une seconde demande ferme toujours, copie de secours gardée : la
    /// fenêtre ne peut jamais refuser de se fermer.
    fn admettre_fermeture(&mut self) -> bool {
        if self.adieu || !self.modifie() {
            let _ = std::fs::remove_file(&self.chemin_secours);
            return true;
        }
        if self.attente == Some(Action::Fermer) {
            self.secourir();
            return true;
        }
        self.accueil = None;
        self.attente = Some(Action::Fermer);
        false
    }

    /// Fermeture admise : les réglages sont écrits
    /// tout de suite, et un pilote graphique bloqué ne retient pas le programme.
    fn fermer(&mut self) {
        if !std::mem::replace(&mut self.fermeture, true) {
            self.enregistrer_reglages();
            self.enregistrer_matieres();
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(3));
                std::process::exit(0);
            });
        }
    }

    fn exporter(&mut self, chemin: &Path) {
        let etat = self.etat();
        let Some(r) = self.resultat.as_ref().filter(|r| Some(&r.etat) == etat.as_ref()) else { return };
        let nom = chemin.display().to_string();
        self.boite = Some(match reglages::ecrire_gcode(chemin, &r.programme.lignes) {
            Ok(()) => {
                let s = r.programme.stats;
                let bilan = remplir(
                    tr("export_bilan"),
                    &[
                        ("chemin", nom),
                        ("lignes", r.programme.lignes.len().to_string()),
                        ("coupe", format!("{:.0}", s.coupe)),
                        ("deplacement", format!("{:.0}", s.deplacement)),
                        ("duree", duree(r.programme.duree())),
                    ],
                );
                (bilan, r.programme.avertissements.iter().map(texte).collect())
            }
            Err(e) => (
                tr("export_refuse").into(),
                vec![remplir(tr("export_echec"), &[("chemin", nom), ("erreur", e.to_string())])],
            ),
        });
    }

    /// Un réglage a changé : parcours et refus ne valent plus.
    fn perimer(&mut self) {
        let etat = self.etat();
        if self.resultat.as_ref().is_some_and(|r| Some(&r.etat) != etat.as_ref()) {
            self.resultat = None;
            self.perime = true;
        }
    }

    // ------------------------------------------------------------ interface
    fn barre(&mut self, ui: &mut egui::Ui) {
        let plein = self.document.as_ref().is_some_and(|d| !d.vide());
        let ctx = ui.ctx().clone();
        let raccourci = |cle, m| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, cle)));
        let libre = self.calcul.is_none() && !self.interroge();
        let bouton = |ui: &mut egui::Ui, cle: &str, actif: bool, touche: Option<(Modifiers, Key)>| {
            let actif = actif && libre;
            ui.add_enabled(actif, egui::Button::new(tr(cle))).clicked()
                | (touche.is_some_and(|(m, k)| raccourci(k, m)) && actif)
        };
        ui.horizontal_wrapped(|ui| {
            if bouton(ui, "action_ouvrir", true, Some((Modifiers::COMMAND, Key::O))) {
                self.demander(Action::Choisir, &ctx);
            }
            let mut recent = None;
            ui.add_enabled_ui(libre && !self.reglages.recents.is_empty(), |ui| {
                ui.menu_button(tr("action_recents"), |ui| {
                    for c in &self.reglages.recents {
                        let nom = c.file_name().unwrap_or_default().to_string_lossy();
                        if ui.button(nom).on_hover_text(c.display().to_string()).clicked() {
                            recent = Some(c.clone());
                        }
                    }
                });
            });
            if let Some(c) = recent {
                self.demander(Action::Ouvrir(c), &ctx);
            }
            // Ctrl+Maj+S d'abord : Ctrl+S seul l'accepterait aussi.
            let sous = raccourci(Key::S, Modifiers::COMMAND | Modifiers::SHIFT) && libre && self.document.is_some();
            let a_enregistrer = self.modifie() || (self.document.is_some() && self.projet.is_none());
            if bouton(ui, "action_enregistrer", a_enregistrer, Some((Modifiers::COMMAND, Key::S))) {
                self.enregistrer(&ctx);
            }
            if bouton(ui, "action_enregistrer_sous", self.document.is_some(), None) || sous {
                self.choix = Some(Choix::EnregistrerSous);
            }
            if bouton(ui, "action_recharger", self.document.is_some(), Some((Modifiers::NONE, Key::F5))) {
                self.relire();
            }
            ui.separator();
            if bouton(ui, "action_calculer", plein, Some((Modifiers::COMMAND, Key::R))) {
                self.calculer(&ctx, Suite::Montrer);
            }
            if bouton(ui, "action_dessin", self.resultat.is_some(), None) {
                self.resultat = None;
            }
            if bouton(ui, "action_exporter", plein, Some((Modifiers::COMMAND, Key::E))) {
                self.calculer(&ctx, Suite::Exporter);
            }
            ui.separator();
            if ui.button(tr("action_ajuster")).clicked() {
                self.vue.ajuster();
            }
            ui.toggle_value(&mut self.voir_matieres, tr("matieres"));
            if ui.button(tr("a_propos")).clicked() {
                self.a_propos = true;
            }
            if ui.button(tr("action_quitter")).clicked() || raccourci(Key::Q, Modifiers::COMMAND) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
    }

    fn panneau_calques(&mut self, ui: &mut egui::Ui) {
        ui.heading(tr("groupe_calques"));
        let mm_s = self.reglages.vitesse_mm_s;
        let Some(d) = &mut self.document else {
            ui.weak(tr("invite"));
            return;
        };
        let mut echange = None;
        let mut dernier = None;
        let mut vider = None;
        let mut recolorer = None;
        let mut choisir = None;
        let prises: Vec<String> = d.calques.iter().map(|c| c.couleur.clone()).collect();
        let n = d.calques.len();
        egui::Grid::new("calques").striped(true).spacing([8.0, 6.0]).show(ui, |ui| {
            for c in ["col_couleur", "col_actif", "col_vitesse", "col_puissance", "col_passes", "col_air"] {
                ui.strong(tr(c));
            }
            ui.end_row();
            for (i, c) in d.calques.iter_mut().enumerate() {
                let fond = couleur(&c.couleur);
                let encre = if clair(fond) { Color32::BLACK } else { Color32::WHITE };
                let nom = if c.nom.is_empty() { &c.couleur } else { &c.nom };
                let etiquette = egui::Button::new(RichText::new(nom).color(encre)).fill(fond).truncate();
                let (couleur_du_calque, vide) = (c.couleur.clone(), !c.present);
                egui::containers::menu::MenuButton::from_button(etiquette.min_size(egui::vec2(82.0, 22.0))).ui(ui, |ui| {
                    ui.label(tr("calque_nom"));
                    ui.add(egui::TextEdit::singleline(&mut c.nom).hint_text(tr("operation_exemple")).desired_width(150.0));
                    ui.label(tr("calque_couleur"));
                    egui::Grid::new("palette").spacing([4.0, 4.0]).min_col_width(0.0).show(ui, |ui| {
                        for (k, p) in PALETTE.into_iter().enumerate() {
                            let libre = prises.iter().all(|x| x != p);
                            let b = egui::Button::new("").fill(couleur(p)).min_size(egui::vec2(24.0, 24.0));
                            if ui.add_enabled(libre, b).clicked() {
                                recolorer = Some((couleur_du_calque.clone(), p));
                                ui.close();
                            }
                            if k % 8 == 7 {
                                ui.end_row();
                            }
                        }
                    });
                });
                ui.checkbox(&mut c.actif, "").on_hover_text(tr(if vide { "calque_vide" } else { "col_actif" }));
                let mut coupe = c.coupe();
                saisir_coupe(ui, true, &mut coupe, mm_s);
                if coupe != c.coupe() {
                    c.appliquer(&coupe);
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("⬆").small()).on_hover_text(tr("monter")).clicked() {
                        echange = Some((i - 1, i));
                    }
                    if ui.add_enabled(i + 1 < n, egui::Button::new("⬇").small()).on_hover_text(tr("descendre")).clicked() {
                        echange = Some((i, i + 1));
                    }
                    ui.menu_button("☰", |ui| {
                        if ui.button(tr("reglages_copier")).clicked() {
                            self.copie = Some(c.coupe());
                        }
                        if ui.add_enabled(self.copie.is_some(), egui::Button::new(tr("reglages_coller"))).clicked() {
                            c.appliquer(&self.copie.unwrap());
                        }
                        ui.separator();
                        ui.add_enabled_ui(!self.matieres.is_empty(), |ui| {
                            ui.menu_button(tr("matiere_appliquer"), |ui| {
                                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                                    for r in matieres::ordre(&self.matieres) {
                                        let m = &self.matieres[r];
                                        if ui.button(titre_matiere(m)).on_hover_text(resume(&m.coupe, mm_s)).clicked() {
                                            c.appliquer(&m.coupe);
                                        }
                                    }
                                });
                            });
                        });
                        if ui.button(tr("matiere_garder")).clicked() {
                            self.matieres.push(Matiere {
                                nom: tr("matiere_neuve").into(),
                                epaisseur: 0.0,
                                operation: String::new(),
                                coupe: c.coupe(),
                            });
                            self.voir_matieres = true;
                        }
                        ui.separator();
                        if ui.button(tr("reglages_defaut")).on_hover_text(tr("reglages_defaut_aide")).clicked() {
                            self.reglages.coupe_defaut = c.coupe();
                        }
                        if ui.add_enabled(i + 1 < n, egui::Button::new(tr("calque_dernier"))).clicked() {
                            dernier = Some(i);
                        }
                        if ui.add_enabled(!vide, egui::Button::new(tr("calque_choisir"))).clicked() {
                            choisir = Some(c.couleur.clone());
                        }
                        let b = ui.add_enabled(vide, egui::Button::new(tr("calque_supprimer")));
                        if b.on_disabled_hover_text(tr("calque_supprimer_aide")).clicked() {
                            vider = Some(i);
                        }
                    });
                });
                ui.end_row();
            }
        });
        if let Some((a, b)) = echange {
            d.calques.swap(a, b);
        }
        if let Some(i) = dernier {
            d.calques[i..].rotate_left(1);
        }
        if let Some(i) = vider {
            d.calques.remove(i);
        }
        if let Some(c) = choisir {
            self.choisis = d.contours_de(&c);
        }
        let r = recolorer.map(|(ancienne, nouvelle)| d.recolorer(&ancienne, nouvelle));
        if ui.button(tr("calque_ajouter")).on_hover_text(tr("calque_ajouter_aide")).clicked() {
            let c = couleur_libre(&d.calques);
            d.calques.push(Calque { present: false, ..Calque::new(&c, &self.reglages.coupe_defaut) });
        }
        if let Some(r) = r {
            self.apres_lecture(r);
        }
        ui.weak(tr("ordre_aide"));
        self.panneau_choisis(ui);
    }

    /// Contours choisis : le calque où les mettre.
    fn panneau_choisis(&mut self, ui: &mut egui::Ui) {
        let Some(d) = self.document.as_ref().filter(|_| self.resultat.is_none()) else { return };
        if self.choisis.is_empty() {
            ui.weak(tr("choisir_aide"));
            return;
        }
        let mut vers = None;
        ui.strong(remplir(tr("choisis"), &[("nombre", self.choisis.len().to_string())]));
        ui.horizontal_wrapped(|ui| {
            for c in &d.calques {
                let fond = couleur(&c.couleur);
                let encre = if clair(fond) { Color32::BLACK } else { Color32::WHITE };
                let nom = if c.nom.is_empty() { &c.couleur } else { &c.nom };
                if ui.add(egui::Button::new(RichText::new(nom).color(encre)).fill(fond)).clicked() {
                    vers = Some(c.couleur.clone());
                }
            }
            if ui.button(tr("calque_nouveau")).clicked() {
                vers = Some(couleur_libre(&d.calques));
            }
        });
        if let Some(c) = vers {
            self.affecter(&c);
        }
    }

    fn panneau_dessin(&mut self, ui: &mut egui::Ui) {
        let zone = self.zone();
        let Some(d) = &mut self.document else { return };
        ui.separator();
        ui.heading(tr("groupe_dessin"));
        let dedans = d.dans_zone(zone);
        if !d.vide() {
            let valeurs = [("l", format!("{:.2}", d.taille.0)), ("h", format!("{:.2}", d.taille.1))];
            let t = remplir(tr(if dedans { "taille" } else { "taille_dehors" }), &valeurs);
            if dedans {
                ui.label(t);
            } else {
                ui.label(RichText::new(t).strong().color(Color32::from_rgb(0xC6, 0x28, 0x28)));
            }
        }
        let mut relire = None;
        // Forme à appliquer une fois la saisie finie : le fichier est recalculé.
        let mut finie = false;
        ui.horizontal(|ui| {
            choisir_ancre(ui, &mut self.ancre);
            ui.vertical(|ui| {
                ui.label(remplir(tr("ancre_choisie"), &[("point", nom_ancre(self.ancre).into())]))
                    .on_hover_text(tr("ancre_bulle"));
                ui.weak(tr("ancre_aide"));
                ui.horizontal(|ui| {
                    if ui.button(tr("caler")).on_hover_text(tr("caler_aide")).clicked() {
                        d.caler(self.ancre, zone);
                    }
                    if ui.button(tr("centrer")).on_hover_text(tr("centrer_aide")).clicked() {
                        d.caler((0.5, 0.5), zone);
                    }
                });
            });
        });
        let mut forme = None;
        egui::Grid::new("dessin").spacing([12.0, 6.0]).show(ui, |ui| {
            let avant = d.point(self.ancre);
            let mut p = avant;
            ui.label("X");
            ui.add(cote(&mut p.0).range(-10_000..=10_000));
            ui.label("Y");
            ui.add(cote(&mut p.1).range(-10_000..=10_000));
            ui.end_row();
            if p != avant {
                d.poser(self.ancre, p);
            }
            // Proportions gardées : largeur, hauteur et échelle vont ensemble.
            let agrandi = self.saisie.echelle / d.forme.echelle;
            for (cle, t) in [("largeur", d.taille.0), ("hauteur", d.taille.1)] {
                ui.label(tr(cle));
                let mut v = t * agrandi;
                let r = ui.add_enabled(t > 0.0, cote(&mut v).range(0.01..=10_000.0));
                if r.changed() {
                    self.saisie.echelle = d.forme.echelle * v / t;
                }
                finie |= r.lost_focus() || r.drag_stopped();
            }
            ui.end_row();
            ui.label(tr("echelle"));
            let mut e = self.saisie.echelle * 100.0;
            let r = ui.add(DragValue::new(&mut e).range(ECHELLE.0 * 100.0..=ECHELLE.1 * 100.0).max_decimals(2).suffix(" %"));
            if r.changed() {
                self.saisie.echelle = e / 100.0;
            }
            finie |= r.lost_focus() || r.drag_stopped();
            ui.label(tr("rotation"));
            let mut a = self.saisie.rotation;
            let r = ui.add(DragValue::new(&mut a).range(-360.0..=360.0).max_decimals(2).suffix(" °"));
            if r.changed() {
                self.saisie.rotation = a;
            }
            finie |= r.lost_focus() || r.drag_stopped();
            ui.end_row();
            if d.sans_unite {
                ui.label(tr("unite"));
                let mut u = d.unite_mm;
                let nom = UNITES.iter().find(|x| x.1 == u).map_or("", |x| tr(x.0));
                egui::ComboBox::from_id_salt("unite").selected_text(nom).show_ui(ui, |ui| {
                    for (cle, mm) in UNITES {
                        ui.selectable_value(&mut u, mm, tr(cle));
                    }
                });
                if u != d.unite_mm {
                    relire = Some(u);
                }
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            for (cle, f) in [
                ("tourner_gauche", d.forme.tournee(90.0)),
                ("tourner_droite", d.forme.tournee(-90.0)),
                ("miroir_gauche_droite", d.forme.retournee(false)),
                ("miroir_haut_bas", d.forme.retournee(true)),
            ] {
                if ui.button(tr(cle)).clicked() {
                    forme = Some(f);
                }
            }
        });
        let annuler = ui
            .add_enabled(!self.annulations.is_empty(), egui::Button::new(tr("annuler_placement")))
            .on_hover_text(tr("annuler_placement_aide"))
            .clicked();
        egui::CollapsingHeader::new(tr("notes")).default_open(!d.notes.is_empty()).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut d.notes).desired_rows(3).desired_width(f32::INFINITY));
        });
        if relire.is_some() {
            self.recharger(relire);
        } else if let Some(f) = forme {
            self.transformer(f);
        } else if finie {
            // -90 tapé vaut 270.
            self.transformer(self.saisie.tournee(0.0));
        } else if annuler {
            self.annuler_placement();
        }
    }

    fn choix_machine(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if !self.reglages.autres_machines.is_empty() {
                let mut choisie = None;
                egui::ComboBox::from_id_salt("machines").selected_text("").width(20.0).show_ui(ui, |ui| {
                    let _ = ui.selectable_label(true, nom_machine(&self.reglages.machine));
                    for (i, m) in self.reglages.autres_machines.iter().enumerate() {
                        if ui.selectable_label(false, nom_machine(m)).clicked() {
                            choisie = Some(i);
                        }
                    }
                });
                if let Some(i) = choisie {
                    self.reglages.choisir_machine(i);
                }
            }
            ui.add(egui::TextEdit::singleline(&mut self.reglages.machine.nom).hint_text(tr("machine_sans_nom")).desired_width(200.0));
            if ui.button(tr("machine_ajouter")).on_hover_text(tr("machine_ajouter_aide")).clicked() {
                let copie = Machine { nom: tr("machine_neuve").into(), ..self.reglages.machine.clone() };
                self.reglages.autres_machines.push(std::mem::replace(&mut self.reglages.machine, copie));
            }
            if !self.reglages.autres_machines.is_empty() && ui.button(tr("supprimer")).clicked() {
                self.supprimer = Some(Suppression::Machine);
            }
        });
    }

    fn panneau_machine(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.heading(tr("groupe_machine"));
        self.choix_machine(ui);
        let mm_s = self.reglages.vitesse_mm_s;
        let m = &mut self.reglages.machine;
        egui::Grid::new("machine").spacing([12.0, 6.0]).show(ui, |ui| {
            for (cle, v) in [("etiquette_zone_x", &mut m.largeur), ("etiquette_zone_y", &mut m.hauteur)] {
                ui.label(tr(cle));
                ui.add(DragValue::new(v).range(1..=10_000).max_decimals(1).suffix(" mm"));
                ui.end_row();
            }
            ui.label(tr("etiquette_smax")).on_hover_text(tr("smax_aide"));
            ui.add(DragValue::new(&mut m.s_max).range(1..=100_000).max_decimals(0)).on_hover_text(tr("smax_aide"));
            ui.end_row();
            ui.label(tr("etiquette_deplacement")).on_hover_text(tr("deplacement_aide"));
            saisir_vitesse(ui, &mut m.vitesse_deplacement, mm_s).on_hover_text(tr("deplacement_aide"));
            ui.end_row();
            ui.label(tr("etiquette_acceleration")).on_hover_text(tr("acceleration_aide"));
            ui.add(DragValue::new(&mut m.acceleration).range(1..=100_000).max_decimals(0).speed(5).suffix(" mm/s²"))
                .on_hover_text(tr("acceleration_aide"));
            ui.end_row();
            ui.label(tr("etiquette_jonction")).on_hover_text(tr("jonction_aide"));
            ui.add(DragValue::new(&mut m.ecart_jonction).range(0.0..=1.0).max_decimals(3).speed(0.001).suffix(" mm"))
                .on_hover_text(tr("jonction_aide"));
            ui.end_row();
            ui.label(tr("etiquette_mode"));
            let nom = |mode| tr(if mode == Mode::M4 { "mode_m4" } else { "mode_m3" });
            egui::ComboBox::from_id_salt("mode").selected_text(nom(m.mode_puissance)).show_ui(ui, |ui| {
                for mode in [Mode::M4, Mode::M3] {
                    ui.selectable_value(&mut m.mode_puissance, mode, nom(mode));
                }
            });
            ui.end_row();
        });
        ui.checkbox(&mut m.annuler_g92, tr("etiquette_annuler_g92")).on_hover_text(tr("annuler_g92_aide"));
    }

    fn panneau_bas(&mut self, ui: &mut egui::Ui) {
        if let Some(r) = &self.resultat {
            ui.horizontal(|ui| {
                let fin = r.programme.duree();
                if ui.button(if self.joue { "⏸" } else { "▶" }).on_hover_text(tr("lecture")).clicked() {
                    self.joue = !self.joue;
                    if self.joue && self.curseur >= fin {
                        self.curseur = 0.0;
                    }
                }
                egui::ComboBox::from_id_salt("allure").width(60.0).selected_text(format!("× {}", self.allure)).show_ui(ui, |ui| {
                    for a in LECTURES {
                        ui.selectable_value(&mut self.allure, a, format!("× {a}"));
                    }
                });
                if self.joue {
                    // Borné : après une pause de l'affichage, pas de bond.
                    let ecoule = ui.input(|i| i.stable_dt).min(0.1) as f64;
                    self.curseur = (self.curseur + ecoule * self.allure).min(fin);
                    self.joue = self.curseur < fin;
                    ui.ctx().request_repaint();
                }
                let large = (ui.available_width() - 270.0).max(100.0);
                ui.spacing_mut().slider_width = large;
                if ui.add(egui::Slider::new(&mut self.curseur, 0.0..=fin).show_value(false)).dragged() {
                    self.joue = false;
                }
                ui.label(duree(self.curseur));
                ui.checkbox(&mut self.deplacements, tr("voir_deplacements"));
            });
            let s = r.programme.stats;
            ui.label(remplir(
                tr("etat_parcours"),
                &[
                    ("coupe", format!("{:.0}", s.coupe)),
                    ("deplacement", format!("{:.0}", s.deplacement)),
                    ("duree", duree(r.programme.duree())),
                ],
            ))
            .on_hover_text(tr("duree_aide"));
        } else if self.calcul.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("etat_calcul"));
            });
        } else if self.perime {
            ui.label(tr("etat_perime"));
        }
        // Toujours visibles : ce qui est écarté du fichier doit se voir.
        let mut avis: Vec<String> = self.refus.clone();
        avis.extend(self.resultat.iter().flat_map(|r| &r.programme.avertissements).map(texte));
        avis.extend(self.document.iter().flat_map(|d| &d.messages).chain(&self.avis).map(texte));
        egui::ScrollArea::vertical().max_height(110.0).auto_shrink([false, true]).show(ui, |ui| {
            for a in avis {
                ui.label(format!("• {a}"));
            }
        });
    }

    fn bandeau_maj(&mut self, ctx: &egui::Context) {
        match &self.maj {
            Maj::Recherche { demandee, fin } => {
                let demandee = *demandee;
                match fin.try_recv() {
                    Ok(Ok(Some(d))) if demandee || d.version != self.reglages.version_ignoree => {
                        // Le bandeau est sous la fenêtre « À propos ».
                        self.a_propos &= !demandee;
                        self.maj = Maj::Proposee(d);
                    }
                    Ok(Ok(None)) if demandee => self.maj = Maj::Reponse(tr("maj_a_jour").into()),
                    Ok(Err(e)) if demandee => self.maj = Maj::Reponse(remplir(tr("maj_introuvable"), &[("erreur", e)])),
                    // Au démarrage, hors ligne : sans importance, on réessaiera au prochain lancement.
                    Ok(_) => self.maj = Maj::Rien,
                    Err(_) => {}
                }
            }
            Maj::Installation(rx) => {
                if let Ok(r) = rx.try_recv() {
                    self.maj = Maj::Bilan(match r {
                        Ok(()) => tr("maj_faite").into(),
                        Err(e) => remplir(tr("maj_echec"), &[("erreur", e)]),
                    });
                }
            }
            _ => {}
        }
        if matches!(self.maj, Maj::Rien | Maj::Recherche { .. } | Maj::Reponse(_)) {
            return;
        }
        // L'installeur ferme GravCraft : pas avec un travail non enregistré.
        let libre = !self.modifie() && self.calcul.is_none();
        let mut suite = None;
        egui::TopBottomPanel::top("maj").show(ctx, |ui| {
            ui.horizontal(|ui| match &self.maj {
                Maj::Proposee(d) => {
                    ui.strong(remplir(tr("maj_disponible"), &[("version", d.version.clone())]));
                    if d.installable() {
                        let b = ui.add_enabled(libre, egui::Button::new(tr("maj_installer")));
                        if b.on_disabled_hover_text(tr("maj_enregistrer_avant")).clicked() {
                            let (tx, rx) = channel();
                            let (d, ctx) = (d.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                let _ = tx.send(d.installer());
                                ctx.request_repaint();
                            });
                            suite = Some(Maj::Installation(rx));
                        }
                        ui.hyperlink_to(tr("maj_nouveautes"), maj::PAGE);
                    } else {
                        ui.hyperlink_to(tr("maj_page"), maj::PAGE);
                    }
                    if ui.button(tr("maj_plus_tard")).clicked() {
                        suite = Some(Maj::Rien);
                    }
                    if ui.button(tr("maj_ignorer")).clicked() {
                        self.reglages.version_ignoree = d.version.clone();
                        suite = Some(Maj::Rien);
                    }
                }
                Maj::Installation(_) => {
                    ui.spinner();
                    ui.label(tr("maj_en_cours"));
                }
                Maj::Bilan(t) => {
                    ui.label(t);
                    if ui.button(tr("fermer")).clicked() {
                        suite = Some(Maj::Rien);
                    }
                }
                _ => {}
            });
        });
        if let Some(s) = suite {
            self.maj = s;
        }
    }

    fn bandeau_secours(&mut self, ctx: &egui::Context) {
        let Some(c) = self.a_recuperer.first().cloned() else { return };
        egui::TopBottomPanel::top("secours").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong(tr("secours_trouve"));
                // Récupérer remplace le travail ouvert : pas s'il est modifié.
                let libre = !self.modifie() && self.calcul.is_none();
                if ui.add_enabled(libre, egui::Button::new(tr("secours_reprendre"))).clicked() {
                    self.recuperer(&c);
                }
                if ui.button(tr("maj_plus_tard")).clicked() {
                    self.a_recuperer.clear();
                }
                if ui.button(tr("supprimer")).clicked() {
                    self.oublier_secours(&c);
                }
            });
        });
    }

    fn fenetre_matieres(&mut self, ctx: &egui::Context) {
        let mut ouverte = self.voir_matieres;
        let mm_s = self.reglages.vitesse_mm_s;
        egui::Window::new(tr("matieres")).open(&mut ouverte).default_width(720.0).default_pos([40.0, 80.0]).show(ctx, |ui| {
            ui.weak(tr("matieres_aide"));
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                egui::Grid::new("matieres").striped(true).spacing([8.0, 6.0]).show(ui, |ui| {
                    for c in ["col_matiere", "col_epaisseur", "col_operation", "col_vitesse", "col_puissance", "col_passes", "col_air"] {
                        ui.strong(tr(c));
                    }
                    ui.end_row();
                    for (i, m) in self.matieres.iter_mut().enumerate() {
                        ui.add_sized([150.0, 20.0], egui::TextEdit::singleline(&mut m.nom));
                        ui.add(DragValue::new(&mut m.epaisseur).range(0.0..=1000.0).max_decimals(2).speed(0.1).suffix(" mm"));
                        ui.add_sized([100.0, 20.0], egui::TextEdit::singleline(&mut m.operation).hint_text(tr("operation_exemple")));
                        saisir_coupe(ui, true, &mut m.coupe, mm_s);
                        if ui.button("✖").on_hover_text(tr("supprimer")).clicked() {
                            self.supprimer = Some(Suppression::Matiere(i));
                        }
                        ui.end_row();
                    }
                });
            });
            ui.horizontal(|ui| {
                if ui.button(tr("matiere_ajouter")).clicked() {
                    self.matieres.push(Matiere {
                        nom: tr("matiere_neuve").into(),
                        epaisseur: 0.0,
                        operation: String::new(),
                        coupe: self.reglages.coupe_defaut,
                    });
                }
                if ui.button(tr("matieres_trier")).clicked() {
                    self.matieres = matieres::ordre(&self.matieres).into_iter().map(|i| self.matieres[i].clone()).collect();
                }
                if ui.button(tr("matieres_importer")).clicked() {
                    self.choix = Some(Choix::ImporterMatieres);
                }
                if ui.add_enabled(!self.matieres.is_empty(), egui::Button::new(tr("matieres_exporter"))).clicked() {
                    self.choix = Some(Choix::ExporterMatieres);
                }
            });
        });
        self.voir_matieres = ouverte;
    }

    /// Une question ou un message attend une réponse.
    fn interroge(&self) -> bool {
        self.boite.is_some() || self.attente.is_some() || self.supprimer.is_some()
    }

    fn demande_enregistrer(&mut self, ctx: &egui::Context) {
        let Some(action) = self.attente.clone() else { return };
        let mut reponse = None;
        let r = egui::Modal::new("attente".into()).show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.strong(remplir(tr("enregistrer_question"), &[("nom", self.nom_travail())]));
            ui.horizontal(|ui| {
                for (cle, garder) in [("action_enregistrer", true), ("enregistrer_non", false)] {
                    if ui.button(tr(cle)).clicked() {
                        reponse = Some(garder);
                    }
                }
                ui.button(tr("annuler")).clicked()
            })
            .inner
        });
        match reponse {
            Some(true) => {
                self.attente = None;
                self.apres = Some(action);
                self.enregistrer(ctx);
            }
            Some(false) => {
                self.attente = None;
                self.agir(action, ctx);
            }
            None if r.inner || r.should_close() => self.attente = None,
            None => {}
        }
    }

    fn demande_supprimer(&mut self, ctx: &egui::Context) {
        let Some(quoi) = self.supprimer else { return };
        let nom = match quoi {
            Suppression::Machine => nom_machine(&self.reglages.machine),
            Suppression::Matiere(i) => self.matieres.get(i).map(titre_matiere).unwrap_or_default(),
        };
        let mut oui = false;
        let r = egui::Modal::new("supprimer".into()).show(ctx, |ui| {
            ui.set_max_width(520.0);
            ui.strong(remplir(tr("supprimer_question"), &[("nom", nom)]));
            ui.horizontal(|ui| {
                oui = ui.button(tr("supprimer")).clicked();
                ui.button(tr("annuler")).clicked()
            })
            .inner
        });
        if oui {
            match quoi {
                Suppression::Machine if !self.reglages.autres_machines.is_empty() => {
                    self.reglages.machine = self.reglages.autres_machines.remove(0);
                }
                Suppression::Matiere(i) if i < self.matieres.len() => {
                    self.matieres.remove(i);
                }
                _ => {}
            }
        }
        if oui || r.inner || r.should_close() {
            self.supprimer = None;
        }
    }

    fn nom_travail(&self) -> String {
        let c = self.projet.as_ref().or(self.document.as_ref().map(|d| &d.chemin));
        c.and_then(|c| c.file_name()).unwrap_or_default().to_string_lossy().into_owned()
    }

    fn mettre_titre(&mut self, ctx: &egui::Context) {
        let titre = match self.nom_travail() {
            n if n.is_empty() => "GravCraft".to_string(),
            n => format!("{}{n} - GravCraft", if self.modifie() { "* " } else { "" }),
        };
        if titre != self.titre {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(titre.clone()));
            self.titre = titre;
        }
    }

    fn boites(&mut self, ctx: &egui::Context) {
        self.demande_supprimer(ctx);
        self.demande_enregistrer(ctx);
        if let Some((titre, lignes)) = &self.boite {
            let r = egui::Modal::new("boite".into()).show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.strong(titre);
                for l in lignes {
                    ui.label(format!("• {l}"));
                }
                ui.button(tr("fermer")).clicked()
            });
            if r.inner || r.should_close() {
                self.boite = None;
            }
        }
        if self.a_propos {
            let r = egui::Modal::new("a_propos".into()).show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new((self.icone.id(), egui::vec2(56.0, 56.0))));
                    ui.vertical(|ui| {
                        ui.heading(concat!("GravCraft ", env!("CARGO_PKG_VERSION")));
                        ui.label(tr("licence"));
                    });
                });
                ui.horizontal(|ui| {
                    ui.label(tr("theme"));
                    for (t, cle) in [(Theme::Clair, "theme_clair"), (Theme::Sombre, "theme_sombre"), (Theme::Systeme, "theme_systeme")] {
                        ui.selectable_value(&mut self.reglages.theme, t, tr(cle));
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(tr("vitesses_en"));
                    for (v, unite) in [(false, "mm/min"), (true, "mm/s")] {
                        ui.selectable_value(&mut self.reglages.vitesse_mm_s, v, unite);
                    }
                });
                ui.checkbox(&mut self.reglages.accueil, tr("accueil_montrer"));
                if maj::possible() {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut self.reglages.chercher_maj, tr("maj_verifier"));
                        let libre = matches!(self.maj, Maj::Rien | Maj::Reponse(_) | Maj::Proposee(_));
                        if ui.add_enabled(libre, egui::Button::new(tr("maj_maintenant"))).clicked() {
                            self.reglages.version_ignoree.clear();
                            self.maj = Maj::chercher(ctx, true);
                        }
                        match &self.maj {
                            Maj::Recherche { .. } => drop(ui.spinner()),
                            Maj::Reponse(t) => drop(ui.label(t)),
                            _ => {}
                        }
                    });
                }
                ui.separator();
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for (version, note) in historique(HISTORIQUE, francais()) {
                        ui.strong(version);
                        ui.label(note);
                    }
                });
                ui.button(tr("fermer")).clicked()
            });
            if r.inner || r.should_close() {
                self.a_propos = false;
                if matches!(self.maj, Maj::Reponse(_)) {
                    self.maj = Maj::Rien;
                }
            }
        }
    }

    fn enregistrer_reglages(&mut self) {
        if self.reglages != self.enregistres {
            // Un seul essai par changement, même s'il échoue.
            self.enregistres = self.reglages.clone();
            if let Err(e) = reglages::ecrire(&self.chemin_reglages, &self.reglages) {
                self.avis = vec![Message::new("reglages_echec").avec("erreur", e)];
            }
        }
    }

    fn enregistrer_matieres(&mut self) {
        if self.matieres != self.matieres_enregistrees {
            self.matieres_enregistrees = self.matieres.clone();
            if let Err(e) = matieres::ecrire(&self.chemin_matieres, &self.matieres) {
                self.avis = vec![Message::new("matieres_echec").avec("erreur", e)];
            }
        }
    }

    fn interface(&mut self, ctx: &egui::Context) {
        ctx.set_theme(match self.reglages.theme {
            Theme::Clair => egui::ThemePreference::Light,
            Theme::Sombre => egui::ThemePreference::Dark,
            Theme::Systeme => egui::ThemePreference::System,
        });
        self.relever_calcul();
        let libre = self.calcul.is_none();
        let depose = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone().filter(|p| import::extension(p).is_some() || projet::est_projet(p))));
        if let Some(p) = depose.filter(|_| libre && !self.interroge()) {
            self.demander(Action::Ouvrir(p), ctx);
        }

        self.bandeau_maj(ctx);
        self.bandeau_secours(ctx);
        // Panneaux AVANT la barre : une valeur validée par le clic qui quitte
        // sa case est prise en compte par le bouton qu'il presse.
        egui::SidePanel::right("reglages").resizable(false).exact_width(500.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_enabled_ui(libre, |ui| {
                    self.panneau_calques(ui);
                    self.panneau_dessin(ui);
                    self.panneau_machine(ui);
                });
            });
        });
        egui::TopBottomPanel::top("barre").show(ctx, |ui| {
            ui.add_space(4.0);
            self.barre(ui);
            ui.add_space(4.0);
        });
        if libre && self.resultat.is_none() && !self.interroge() && ctx.memory(|m| m.focused().is_none()) {
            self.suivre_clavier(ctx);
        }
        self.perimer();
        egui::TopBottomPanel::bottom("bas").show(ctx, |ui| {
            ui.add_space(4.0);
            self.panneau_bas(ui);
            ui.add_space(4.0);
        });
        if let Some(d) = &self.document {
            if (self.dessin.1, self.dessin.2) != (self.lecture, d.position) {
                self.dessin = (d.trajets(), self.lecture, d.position);
            }
        }
        let zone = self.zone();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let contenu = match (&self.resultat, &self.document) {
                (Some(r), _) => Contenu::Parcours(&r.parcours, r.programme.avancement(self.curseur), self.deplacements),
                (None, Some(d)) => Contenu::Dessin(&self.dessin.0, &d.calques),
                _ => Contenu::Dessin(&self.dessin.0, &[]),
            };
            // Le parcours calculé, lui, ne se déplace pas : c'est le programme.
            let cadre = self.document.as_ref().filter(|d| self.resultat.is_none() && libre && !d.vide()).map(|d| Cadre {
                position: d.position,
                taille: d.taille,
                rotation: d.forme.rotation,
                dehors: !d.dans_zone(zone),
            });
            let choisis = self.document.as_ref().filter(|_| cadre.is_some()).map_or(vec![], |d| d.traces(&self.choisis));
            let geste = self.vue.montrer(ui, zone, contenu, cadre, &choisis);
            self.suivre_souris(geste);
        });
        if self.voir_matieres {
            self.fenetre_matieres(ctx);
        }
        self.boites(ctx);
        self.mettre_titre(ctx);
        if self.accueil.as_mut().is_some_and(|a| !a.montrer(ctx)) {
            self.accueil = None;
        }
        // Pas pendant une saisie ou un glissement.
        if ctx.memory(|m| m.focused().is_none()) && !ctx.input(|i| i.pointer.any_down()) {
            self.enregistrer_reglages();
            self.enregistrer_matieres();
            self.retenir_placement();
            self.entretenir_secours(ctx);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, fenetre: &mut eframe::Frame) {
        self.interface(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.admettre_fermeture() {
                self.fermer();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                // Fermée depuis la barre des tâches, la question doit se voir.
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        } else if let Some(choix) = self.choix.take() {
            self.choisir_fichier(choix, fenetre, ctx);
        }
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.enregistrer_reglages();
        self.enregistrer_matieres();
    }
}

/// Copies de secours présentes, la plus récente en tête.
fn secours_laisses(dossier: &Path) -> Vec<PathBuf> {
    let mut r: Vec<_> = std::fs::read_dir(dossier)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("secours-") && projet::est_projet(&e.path()))
        .map(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.path()))
        .collect();
    r.sort();
    r.into_iter().rev().map(|x| x.1).collect()
}

fn ajouter_extension(chemin: &Path, extension: &str) -> PathBuf {
    let mut nom = chemin.as_os_str().to_owned();
    nom.push(".");
    nom.push(extension);
    nom.into()
}

/// Plan du dessin et ses neuf points : coins, milieux des côtés, centre.
fn choisir_ancre(ui: &mut egui::Ui, ancre: &mut Point) {
    // Contour du dessin, passant par les huit points du bord ; peint dessous.
    let contour = ui.painter().add(egui::Shape::Noop);
    let mut bord = egui::Rect::NOTHING;
    egui::Grid::new("ancre").spacing([8.0, 2.0]).min_col_width(0.0).show(ui, |ui| {
        for y in [1.0, 0.5, 0.0] {
            for x in [0.0, 0.5, 1.0] {
                let r = ui.radio_value(ancre, (x, y), "");
                // Le rond est à gauche de sa case, qui garde la place d'un texte.
                bord.extend_with(r.rect.left_center() + egui::vec2(ui.spacing().icon_width / 2.0, 0.0));
                r.on_hover_ui(|ui| {
                    ui.set_max_width(320.0);
                    ui.strong(nom_ancre((x, y)));
                    ui.label(tr("ancre_bulle"));
                });
            }
            ui.end_row();
        }
    });
    let trait_ = egui::Stroke::new(1.5_f32, ui.visuals().weak_text_color());
    ui.painter().set(contour, egui::Shape::rect_stroke(bord, 0.0, trait_, egui::StrokeKind::Middle));
}

fn nom_ancre((x, y): Point) -> &'static str {
    let rang = |v: f64| (v * 2.0).round() as usize;
    let noms = [
        ["ancre_bas_gauche", "ancre_bas", "ancre_bas_droite"],
        ["ancre_gauche", "ancre_centre", "ancre_droite"],
        ["ancre_haut_gauche", "ancre_haut", "ancre_haut_droite"],
    ];
    tr(noms[rang(y)][rang(x)])
}

fn cote(v: &mut f64) -> DragValue<'_> {
    DragValue::new(v).max_decimals(2).speed(0.5).suffix(" mm")
}

fn nom_machine(m: &Machine) -> String {
    if m.nom.is_empty() { tr("machine_sans_nom").into() } else { m.nom.clone() }
}

/// « Peuplier 3 mm · Découpe »
fn titre_matiere(m: &Matiere) -> String {
    let mut t = m.nom.clone();
    if m.epaisseur > 0.0 {
        t += &format!(" {} mm", m.epaisseur);
    }
    if !m.operation.is_empty() {
        t += &format!(" · {}", m.operation);
    }
    t
}

fn resume(c: &Coupe, mm_s: bool) -> String {
    let vitesse = if mm_s { format!("{:.1} mm/s", c.vitesse / 60.0) } else { format!("{:.0} mm/min", c.vitesse) };
    format!("{vitesse}, {:.1} %, {} × {}{}", c.puissance, tr("col_passes"), c.passes, if c.air { format!(", {}", tr("col_air")) } else { String::new() })
}

/// Vitesse gardée en mm/min, montrée dans l'unité choisie.
fn saisir_vitesse(ui: &mut egui::Ui, v: &mut f64, mm_s: bool) -> egui::Response {
    if !mm_s {
        return ui.add(DragValue::new(v).range(VITESSE.0..=VITESSE.1).max_decimals(0).speed(10).suffix(" mm/min"));
    }
    let mut x = *v / 60.0;
    let r = ui.add(DragValue::new(&mut x).range(VITESSE.0 / 60.0..=VITESSE.1 / 60.0).max_decimals(2).speed(0.2).suffix(" mm/s"));
    if r.changed() {
        // Le G-code porte des mm/min entiers.
        *v = (x * 60.0).round().clamp(VITESSE.0, VITESSE.1);
    }
    r
}

/// Quatre cases : vitesse, puissance, passes, air.
fn saisir_coupe(ui: &mut egui::Ui, actif: bool, c: &mut Coupe, mm_s: bool) {
    ui.add_enabled_ui(actif, |ui| saisir_vitesse(ui, &mut c.vitesse, mm_s));
    ui.add_enabled(actif, DragValue::new(&mut c.puissance).range(PUISSANCE.0..=PUISSANCE.1).max_decimals(1).speed(0.5).suffix(" %"));
    ui.add_enabled(actif, DragValue::new(&mut c.passes).range(PASSES.0..=PASSES.1).speed(0.1));
    ui.add_enabled_ui(actif, |ui| ui.checkbox(&mut c.air, ""));
}

/// (version, libellé dans la langue) de historique.txt : une ligne par
/// version, champs « en: … », « fr: … » séparés par des tabulations.
fn historique(texte: &str, francais: bool) -> Vec<(&str, &str)> {
    texte
        .lines()
        .filter_map(|l| {
            let (version, reste) = l.split_once('\t')?;
            let champ = |code: &str| reste.split('\t').find_map(|c| c.strip_prefix(code));
            let note = champ(if francais { "fr: " } else { "en: " }).or_else(|| champ("en: ")).unwrap_or(reste);
            Some((version, note.trim()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, RawInput};

    /// L'application sans fenêtre : on lui donne des événements, elle dessine.
    struct Banc {
        ctx: egui::Context,
        app: App,
        dossier: PathBuf,
        modificateurs: Modifiers,
    }

    impl Banc {
        fn new(nom: &str) -> Self {
            let dossier = std::env::temp_dir().join(format!("gravcraft-app-{}-{nom}", std::process::id()));
            std::fs::create_dir_all(&dossier).unwrap();
            let ctx = egui::Context::default();
            let plaque = Path::new(env!("CARGO_MANIFEST_DIR")).join("exemples/plaque.svg");
            let app = App::new(&ctx, dossier.join("r.json"), Some(plaque));
            let mut b = Banc { ctx, app, dossier, modificateurs: Modifiers::NONE };
            b.image(vec![]);
            b
        }
        fn image(&mut self, events: Vec<Event>) {
            let entree = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                events,
                modifiers: self.modificateurs,
                ..Default::default()
            };
            let app = &mut self.app;
            let _ = self.ctx.run(entree, |ctx| app.interface(ctx));
        }
        fn calculer(&mut self) {
            let ctx = self.ctx.clone();
            self.app.calculer(&ctx, Suite::Montrer);
            for _ in 0..500 {
                if self.app.calcul.is_none() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                self.image(vec![]);
            }
            panic!("calcul sans fin");
        }
        fn doc(&mut self) -> &mut Document {
            self.app.document.as_mut().unwrap()
        }
    }

    impl Drop for Banc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dossier);
        }
    }

    /// Le bouton dit toujours ce qu'il a trouvé ; au démarrage, rien ne
    /// s'affiche sans nouvelle version.
    #[test]
    fn recherche_de_version() {
        let mut b = Banc::new("maj");
        for (demandee, trouve) in [(false, Ok(None)), (false, Err("hors ligne".into())), (true, Ok(None)), (true, Err("hors ligne".into()))] {
            let (tx, fin) = channel();
            b.app.a_propos = demandee;
            b.app.maj = Maj::Recherche { demandee, fin };
            b.image(vec![]);
            assert!(matches!(b.app.maj, Maj::Recherche { .. }));
            tx.send(trouve).unwrap();
            b.image(vec![]);
            match &b.app.maj {
                Maj::Reponse(t) => assert!(demandee && !t.contains('{'), "{t}"),
                Maj::Rien => assert!(!demandee),
                _ => panic!("état inattendu"),
            }
        }
    }

    #[test]
    fn export_complet() {
        let mut b = Banc::new("export");
        assert_eq!(b.doc().calques.iter().map(|c| c.couleur.as_str()).collect::<Vec<_>>(), ["#0000FF", "#FF0000"]);
        b.doc().calques[1].puissance = 80.0;
        b.doc().calques[1].passes = 2;
        b.calculer();
        let sortie = b.dossier.join("p.gc");
        b.app.exporter(&sortie);
        let lignes: Vec<String> = std::fs::read_to_string(&sortie).unwrap().lines().map(String::from).collect();
        assert!(lignes.iter().any(|l| l.contains("S800")));
        let l = crate::noyau::lecteur::lire(&lignes);
        assert!(l.erreurs.is_empty() && crate::noyau::lecteur::controler(&l, &Machine::default(), false).is_empty());
    }

    #[test]
    fn un_reglage_change_perime_le_parcours() {
        let mut b = Banc::new("perime");
        b.calculer();
        assert!(b.app.resultat.is_some());
        for t in [0.0, 0.5, 20.0] {
            b.app.curseur = t;
            b.image(vec![]);
        }
        b.doc().calques[0].vitesse = 500.0;
        // Avant même l'image suivante, l'ancien programme ne s'exporte plus.
        let sortie = b.dossier.join("p.gc");
        b.app.exporter(&sortie);
        assert!(!sortie.exists());
        b.image(vec![]);
        assert!(b.app.resultat.is_none() && b.app.perime);
        // Un changement PENDANT le calcul écarte aussi le résultat.
        let ctx = b.ctx.clone();
        b.app.calculer(&ctx, Suite::Montrer);
        b.doc().calques[0].vitesse = 600.0;
        while b.app.calcul.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            b.image(vec![]);
        }
        assert!(b.app.resultat.is_none());
    }

    #[test]
    fn hors_zone_refuse() {
        let mut b = Banc::new("zone");
        b.doc().position.0 = 390.0;
        b.calculer();
        assert!(b.app.resultat.is_none() && b.app.boite.is_some());
        b.image(vec![]);
    }

    #[test]
    fn valeur_tapee_prise_en_compte_par_le_raccourci() {
        let mut b = Banc::new("saisie");
        b.app.saisie.echelle = 2.0; // tapée, pas encore appliquée
        b.calculer();
        assert!((b.doc().taille.0 - 220.0).abs() < 0.1, "{:?}", b.doc().taille);
        assert!(b.app.resultat.is_some());
    }

    #[test]
    fn mauvais_fichier_garde_le_dessin() {
        let mut b = Banc::new("mauvais");
        let mauvais = b.dossier.join("m.svg");
        std::fs::write(&mauvais, "<svg").unwrap();
        let avant = b.doc().clone();
        b.app.ouvrir(&mauvais);
        assert!(b.app.boite.is_some());
        assert_eq!(*b.doc(), avant);
    }

    #[test]
    fn reglages_machine_enregistres() {
        let mut b = Banc::new("machine");
        b.app.reglages.machine.s_max = 255.0;
        b.image(vec![]);
        assert_eq!(reglages::lire(&b.dossier.join("r.json")).0.machine.s_max, 255.0);
    }

    #[test]
    fn placer_a_la_souris() {
        let mut b = Banc::new("souris");
        b.image(vec![]);
        let depart = (b.doc().position, b.doc().taille);
        // Où se trouve un point du dessin à l'écran : même calcul que la vue.
        let vers = |b: &mut Banc, ancre: Point| {
            let p = b.doc().point(ancre);
            b.app.vue.a_l_ecran(p)
        };
        let glisser = |b: &mut Banc, de: egui::Pos2, a: egui::Pos2| {
            let bouton = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            b.image(vec![Event::PointerMoved(de)]);
            b.image(vec![bouton(de, true)]);
            for i in 1..=4 {
                b.image(vec![Event::PointerMoved(de + (a - de) * (i as f32 / 4.0))]);
            }
            b.image(vec![bouton(a, false)]);
            b.image(vec![]);
            b.image(vec![]);
        };
        // Milieu du dessin tiré de 100 mm à droite et 50 mm en haut.
        let (de, a) = (vers(&mut b, (0.5, 0.5)), b.app.vue.a_l_ecran((depart.0 .0 + 155.0, depart.0 .1 + 85.0)));
        glisser(&mut b, de, a);
        let p = b.doc().position;
        assert!((p.0 - depart.0 .0 - 100.0).abs() < 0.2 && (p.1 - depart.0 .1 - 50.0).abs() < 0.2, "{p:?}");
        // Coin haut droit tiré le long de la diagonale : taille doublée, bas gauche fixe.
        // Les poignées sont juste autour du dessin.
        let marge = egui::vec2(6.0, -6.0);
        let (de, a) = (vers(&mut b, (1.0, 1.0)) + marge, vers(&mut b, (2.0, 2.0)) + marge);
        glisser(&mut b, de, a);
        let (q, t) = (b.doc().position, b.doc().taille);
        assert!((q.0 - p.0).abs() < 0.02 && (q.1 - p.1).abs() < 0.02, "{q:?} {p:?}");
        assert!((t.0 / depart.1 .0 - 2.0).abs() < 0.01 && (t.1 / depart.1 .1 - 2.0).abs() < 0.01, "{t:?}");
        // Flèche courbe du coin haut droit : un quart de tour autour du centre.
        let centre = b.doc().point((0.5, 0.5));
        let de = vers(&mut b, (1.0, 1.0)) + marge + egui::vec2(12.0, -12.0);
        let c = b.app.vue.a_l_ecran(centre);
        // À l'écran, Y descend : (x, y) devient (y, -x) dans le sens trigonométrique.
        let a = c + egui::vec2((de - c).y, -(de - c).x);
        glisser(&mut b, de, a);
        assert!((b.doc().forme.rotation - 90.0).abs() < 0.2, "{}", b.doc().forme.rotation);
        let m = b.doc().point((0.5, 0.5));
        assert!((m.0 - centre.0).abs() < 0.3 && (m.1 - centre.1).abs() < 0.3, "{m:?} {centre:?}");
        b.app.annuler_placement();
        b.image(vec![]);
        assert_eq!((b.doc().position, b.doc().forme.rotation), (q, 0.0));
        // Avec Alt, à peu près le même geste tombe sur un multiple de 15°.
        b.modificateurs = Modifiers::ALT;
        glisser(&mut b, de, a + egui::vec2(6.0, 3.0));
        b.modificateurs = Modifiers::NONE;
        assert!((b.doc().forme.rotation - 90.0).abs() < 1e-9, "{}", b.doc().forme.rotation);
        b.app.annuler_placement();
        b.image(vec![]);
        // À côté du dessin : c'est la vue qui bouge.
        let vide = b.app.vue.a_l_ecran((5.0, 395.0));
        glisser(&mut b, vide, vide + egui::vec2(30.0, 20.0));
        assert_eq!((b.doc().position, b.doc().taille), (q, t));
        // Deux gestes, deux annulations.
        assert_eq!(b.app.annulations.len(), 2);
        b.app.annuler_placement();
        assert_eq!(b.doc().position, p);
        b.app.annuler_placement();
        b.app.annuler_placement();
        b.image(vec![]);
        assert_eq!((b.doc().position, b.doc().taille), depart);
        assert!(!b.app.modifie());
        // Parcours affiché : la souris ne déplace plus rien.
        b.calculer();
        let (de, a) = (vers(&mut b, (0.5, 0.5)), vers(&mut b, (1.5, 1.5)));
        glisser(&mut b, de, a);
        assert!(b.doc().position == depart.0 && b.app.resultat.is_some());
    }

    #[test]
    fn choisir_un_contour_et_le_changer_de_calque() {
        let mut b = Banc::new("choisir");
        b.image(vec![]);
        let cliquer = |b: &mut Banc, p: Point, maj: bool| {
            let pos = b.app.vue.a_l_ecran(p);
            let modifiers = if maj { Modifiers::SHIFT } else { Modifiers::NONE };
            b.modificateurs = modifiers;
            let bouton = |pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
            b.image(vec![Event::PointerMoved(pos)]);
            b.image(vec![bouton(true)]);
            b.image(vec![bouton(false)]);
            b.modificateurs = Modifiers::NONE;
            b.image(vec![]);
        };
        cliquer(&mut b, (14.0, 14.0), false);
        assert_eq!(b.app.choisis.len(), 1);
        cliquer(&mut b, (14.0, 66.0), true);
        assert_eq!(b.app.choisis.len(), 2);
        cliquer(&mut b, (14.0, 66.0), true);
        assert_eq!(b.app.choisis.len(), 1);
        // Du rouge au bleu, puis retour.
        b.app.affecter("#0000FF");
        assert_eq!((b.doc().contours_de("#0000FF").len(), b.app.choisis.len()), (3, 0));
        b.image(vec![]);
        b.app.annuler_placement();
        assert_eq!(b.doc().contours_de("#0000FF").len(), 2);
        b.image(vec![]);
        assert!(!b.app.modifie());
        // Vers un calque neuf : le programme porte ses réglages.
        cliquer(&mut b, (14.0, 14.0), false);
        let neuve = couleur_libre(&b.doc().calques);
        b.app.affecter(&neuve);
        let c = b.doc().calques.last_mut().unwrap();
        assert_eq!(c.couleur, neuve);
        (c.vitesse, c.puissance, c.passes) = (444.0, 55.0, 3);
        b.calculer();
        let g = &b.app.resultat.as_ref().unwrap().programme.lignes;
        assert_eq!(g.iter().filter(|l| l.contains("S550 F444")).count(), 3);
        // Renommer un calque ne périme pas le parcours.
        b.doc().calques[0].nom = "Gravure".into();
        b.image(vec![]);
        assert!(b.app.resultat.is_some());
        // Clic dans le vide : plus rien de choisi.
        b.app.resultat = None;
        b.app.choisis = b.doc().tous_les_contours();
        b.image(vec![]);
        cliquer(&mut b, (300.0, 300.0), false);
        assert!(b.app.choisis.is_empty());
    }

    #[test]
    fn placer_au_clavier_et_par_le_point_de_reference() {
        let mut b = Banc::new("clavier");
        let (x, y) = b.doc().position;
        let touche = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        b.image(vec![touche(Key::ArrowRight, Modifiers::NONE), touche(Key::ArrowUp, Modifiers::NONE)]);
        assert_eq!(b.doc().position, (x + 1.0, y + 1.0));
        b.app.ancre = (1.0, 1.0);
        let coin = b.doc().point((1.0, 1.0));
        b.app.transformer(Forme { echelle: 0.5, rotation: 30.0, miroir: true });
        let c = b.doc().point((1.0, 1.0));
        assert!((c.0 - coin.0).abs() < 1e-9 && (c.1 - coin.1).abs() < 1e-9);
        // Un dessin tourné donne un programme contrôlé, et se garde dans le projet.
        b.calculer();
        assert!(b.app.resultat.is_some() && b.app.modifie());
        // Angle tapé hors de 0 à 360.
        b.app.saisie.rotation = -90.0;
        b.app.transformer(b.app.saisie.tournee(0.0));
        assert_eq!(b.doc().forme.rotation, 270.0);
    }

    #[test]
    fn projet_enregistre_puis_rouvert() {
        let mut b = Banc::new("projet");
        let ctx = b.ctx.clone();
        assert!(!b.app.modifie());
        b.doc().calques[1].puissance = 77.7;
        b.doc().calques.swap(0, 1);
        b.doc().notes = "essai".into();
        b.app.reglages.machine.s_max = 255.0;
        assert!(b.app.modifie());
        b.calculer();
        let attendu = b.app.resultat.as_ref().unwrap().programme.lignes.clone();
        let p = b.dossier.join("p.gravcraft");
        b.app.enregistrer_sous(&p, &ctx);
        assert!(!b.app.modifie() && b.app.boite.is_none());

        // La machine du PC a changé entre-temps : le projet garde la sienne.
        let mut b2 = Banc::new("projet2");
        b2.app.ouvrir(&p);
        assert!(!b2.app.modifie());
        assert_eq!((b2.app.reglages.machine.s_max, b2.app.reglages.autres_machines.len()), (255.0, 1));
        assert!(b2.doc().messages.iter().any(|m| m.cle == "machine_ajoutee"));
        b2.calculer();
        assert_eq!(b2.app.resultat.as_ref().unwrap().programme.lignes, attendu);
        b2.app.reglages.machine.s_max = 1000.0;
        assert!(b2.app.modifie());
        assert_eq!(b2.app.reglages.recents[0], p);
    }

    #[test]
    fn projet_abime_garde_le_travail() {
        let mut b = Banc::new("projet-abime");
        let p = b.dossier.join("p.gravcraft");
        std::fs::write(&p, "{").unwrap();
        let avant = b.doc().clone();
        b.app.ouvrir(&p);
        assert!(b.app.boite.is_some() && b.app.projet.is_none());
        assert_eq!(*b.doc(), avant);
    }

    #[test]
    fn fermer_un_travail_modifie() {
        let mut b = Banc::new("fermer");
        let ctx = b.ctx.clone();
        assert!(b.app.admettre_fermeture());
        b.doc().calques[0].passes = 4;
        // Première demande : question ; la fenêtre reste utilisable.
        assert!(!b.app.admettre_fermeture());
        b.image(vec![]);
        assert_eq!(b.app.attente, Some(Action::Fermer));
        // Seconde demande : fermée quand même, avec une copie de secours.
        assert!(b.app.admettre_fermeture());
        let secours = b.app.chemin_secours.clone();
        assert!(secours.exists());
        // « Ne pas enregistrer » : fermée sans copie.
        b.app.attente = None;
        b.app.agir(Action::Fermer, &ctx);
        assert!(b.app.admettre_fermeture() && !secours.exists());
    }

    #[test]
    fn enregistrer_puis_ouvrir_un_autre() {
        let mut b = Banc::new("suite");
        let ctx = b.ctx.clone();
        let p = b.dossier.join("p.gravcraft");
        b.app.enregistrer_sous(&p, &ctx);
        b.doc().position.0 += 1.0;
        let plaque = b.doc().chemin.clone();
        b.app.demander(Action::Ouvrir(plaque.clone()), &ctx);
        assert_eq!(b.app.projet.as_ref(), Some(&p));
        // « Enregistrer » dans la question.
        b.app.apres = b.app.attente.take();
        b.app.enregistrer(&ctx);
        assert!(b.app.projet.is_none() && b.doc().chemin == plaque);
        let x = projet::lire(&p).ok().unwrap().document.position.0;
        assert_eq!(x, b.doc().position.0 + 1.0);
        // Écriture impossible : l'action est abandonnée, le travail reste.
        b.doc().position.0 += 1.0;
        b.app.projet = Some(b.dossier.join("r.json/x.gravcraft"));
        std::fs::write(b.dossier.join("r.json"), "{}").unwrap();
        b.app.apres = Some(Action::Fermer);
        b.app.enregistrer(&ctx);
        assert!(b.app.boite.is_some() && !b.app.adieu && b.app.modifie());
    }

    #[test]
    fn travail_repris_apres_un_plantage() {
        let mut b = Banc::new("secours");
        let ctx = b.ctx.clone();
        let p = b.dossier.join("p.gravcraft");
        b.app.enregistrer_sous(&p, &ctx);
        b.doc().calques[0].vitesse = 123.0;
        b.image(vec![]);
        assert!(b.app.secouru.is_none(), "trop tôt");
        b.app.secours_le = Instant::now().checked_sub(SECOURS).unwrap();
        b.image(vec![]);
        assert!(b.app.secouru.is_some());
        // Autre séance : même dossier de réglages, autre numéro de processus.
        let ancien = b.dossier.join("secours-1.gravcraft");
        std::fs::rename(&b.app.chemin_secours, &ancien).unwrap();
        let mut app = App::new(&ctx, b.dossier.join("r.json"), None);
        assert_eq!(app.a_recuperer, [ancien.clone()]);
        app.recuperer(&ancien);
        assert_eq!(app.document.as_ref().unwrap().calques[0].vitesse, 123.0);
        assert!(app.modifie() && app.projet.as_ref() == Some(&p));
        assert!(!ancien.exists() && app.chemin_secours.exists() && app.a_recuperer.is_empty());
        // Enregistré : la copie de secours n'a plus de raison d'être.
        app.enregistrer(&ctx);
        app.entretenir_secours(&ctx);
        assert!(!app.modifie() && !app.chemin_secours.exists());
    }

    #[test]
    fn matieres_et_reglages_par_defaut() {
        let mut b = Banc::new("matieres");
        let coupe = Coupe { vitesse: 300.0, puissance: 95.0, passes: 2, air: true };
        b.app.matieres.push(Matiere { nom: "Peuplier".into(), epaisseur: 3.0, operation: "Découpe".into(), coupe });
        b.app.voir_matieres = true;
        b.app.reglages.vitesse_mm_s = true;
        b.app.reglages.theme = Theme::Sombre;
        b.image(vec![]);
        b.image(vec![]);
        assert_eq!(matieres::lire(&b.dossier.join("matieres.json")).0, b.app.matieres);
        // Montrer une valeur en mm/s ne la modifie pas.
        assert_eq!((b.app.matieres[0].coupe, b.doc().calques[0].vitesse), (coupe, 1000.0));
        assert_eq!(titre_matiere(&b.app.matieres[0]), "Peuplier 3 mm · Découpe");
        b.app.reglages.coupe_defaut = coupe;
        let plaque = b.doc().chemin.clone();
        b.app.ouvrir(&plaque);
        assert!(b.doc().calques.iter().all(|c| c.coupe() == coupe));
    }

    #[test]
    fn lecture_du_parcours() {
        let mut b = Banc::new("lecture");
        b.calculer();
        let p = &b.app.resultat.as_ref().unwrap().programme;
        let (n, fin) = (p.lecture.mouvements.len() as f64, p.duree());
        assert!(fin > p.stats.duree, "les accélérations rallongent");
        assert_eq!((p.avancement(0.0) < 1.0, p.avancement(fin), p.avancement(fin * 2.0)), (true, n, n));
        let mut avant = 0.0;
        for i in 0..=1000 {
            let a = p.avancement(fin * i as f64 / 1000.0);
            assert!(a >= avant && a <= n);
            avant = a;
        }
        b.app.curseur = 0.0;
        b.app.joue = true;
        b.app.allure = 200.0;
        for _ in 0..2000 {
            b.image(vec![]);
        }
        assert!(!b.app.joue && b.app.curseur == fin);
    }

    #[test]
    fn accueil_se_passe_et_se_desactive() {
        let mut b = Banc::new("accueil");
        let ctx = b.ctx.clone();
        b.app.accueillir(&ctx);
        // Le fichier passé au lancement est ouvert sans attendre l'accueil.
        assert!(b.app.document.is_some());
        b.image(vec![]);
        assert!(b.app.accueil.is_some());
        let touche = |pressed| Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        b.image(vec![touche(true), touche(false)]);
        assert!(b.app.accueil.is_none());
        // Sans rien faire, il s'efface seul (une image du banc dure 1/60 s).
        b.app.accueillir(&ctx);
        for _ in 0..120 {
            b.image(vec![]);
        }
        assert!(b.app.accueil.is_none());
        b.app.reglages.accueil = false;
        b.app.accueillir(&ctx);
        assert!(b.app.accueil.is_none());
    }

    #[test]
    fn historique_lisible() {
        let h = historique(HISTORIQUE, true);
        assert!(!h.is_empty() && !h[0].1.starts_with("en:"));
        assert_eq!(historique("1.0.0\ten: a\tfr: b", false), [("1.0.0", "a")]);
        assert_eq!(historique("1.0.0\tlibre", true), [("1.0.0", "libre")]);
    }
}

//! Fenêtre principale.

use crate::accueil::{self, Accueil};
use crate::document::Document;
use crate::i18n::{duree, francais, remplir, texte, tr};
use crate::import::{self, EXTENSIONS};
use crate::maj;
use crate::noyau::calques::{Calque, PASSES, PUISSANCE, VITESSE};
use crate::noyau::gcode::{Machine, Mode, Trajets};
use crate::noyau::programme::{produire, Programme};
use crate::noyau::Message;
use crate::reglages::{self, Reglages};
use crate::vue::{clair, couleur, Contenu, Parcours, Vue};
use eframe::egui::{self, Color32, DragValue, Key, KeyboardShortcut, Modifiers, RichText};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

const HISTORIQUE: &str = include_str!("../historique.txt");
const UNITES: [(&str, f64); 4] = [("unite_mm", 1.0), ("unite_cm", 10.0), ("unite_m", 1000.0), ("unite_in", 25.4)];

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
}

struct Calcul {
    etat: Etat,
    suite: Suite,
    fin: Receiver<Result<(Programme, Parcours), Vec<Message>>>,
}

enum Maj {
    Rien,
    Recherche(Receiver<Option<maj::Disponible>>),
    Proposee(maj::Disponible),
    Installation(Receiver<Result<(), String>>),
    Bilan(String),
}

pub struct App {
    chemin_reglages: PathBuf,
    reglages: Reglages,
    enregistres: Reglages,
    avis: Vec<Message>,
    document: Option<Document>,
    /// Change à chaque lecture de fichier.
    lecture: u64,
    /// Trajets en place, et la position pour laquelle ils valent.
    dessin: (Trajets, u64, (f64, f64)),
    /// Échelle affichée (%), appliquée une fois la saisie finie.
    echelle: f64,
    vue: Vue,
    resultat: Option<Resultat>,
    calcul: Option<Calcul>,
    perime: bool,
    curseur: usize,
    deplacements: bool,
    /// Refus du dernier calcul, tant que rien n'a changé.
    refus: Vec<String>,
    boite: Option<(String, Vec<String>)>,
    a_propos: bool,
    choix: Option<Choix>,
    fermeture: bool,
    icone: egui::TextureHandle,
    accueil: Option<Accueil>,
    maj: Maj,
}

impl App {
    pub fn new(ctx: &egui::Context, chemin_reglages: PathBuf, ouvrir: Option<PathBuf>) -> Self {
        ctx.set_theme(egui::Theme::Light);
        ctx.style_mut_of(egui::Theme::Light, |s| s.spacing.item_spacing.y = 6.0);
        let (reglages, avis) = reglages::lire(&chemin_reglages);
        let maj = if reglages.chercher_maj && maj::possible() {
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                // Hors ligne : sans importance, on réessaiera au prochain lancement.
                let _ = tx.send(maj::chercher().ok().flatten());
                ctx.request_repaint();
            });
            Maj::Recherche(rx)
        } else {
            Maj::Rien
        };
        let mut app = App {
            chemin_reglages,
            enregistres: reglages.clone(),
            reglages,
            avis: avis.into_iter().collect(),
            document: None,
            lecture: 0,
            dessin: Default::default(),
            echelle: 100.0,
            vue: Vue::default(),
            resultat: None,
            calcul: None,
            perime: false,
            curseur: 0,
            deplacements: true,
            refus: vec![],
            boite: None,
            a_propos: false,
            choix: None,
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
            calques: d.calques.clone(),
            machine: self.reglages.machine.clone(),
        })
    }

    // ------------------------------------------------------------- fichiers
    fn ouvrir(&mut self, chemin: &Path) {
        match Document::ouvrir(chemin, self.zone()) {
            Ok(d) => {
                self.document = Some(d);
                if let Some(p) = chemin.parent() {
                    self.reglages.dossier = p.to_string_lossy().into_owned();
                }
                self.lu();
            }
            Err(m) => self.boite = Some((tr("import_refuse").into(), vec![texte(&m)])),
        }
    }

    fn recharger(&mut self, unite_mm: Option<f64>) {
        let Some(d) = &mut self.document else { return };
        let unite = unite_mm.unwrap_or(d.unite_mm);
        match d.recharger(self.echelle / 100.0, unite) {
            Ok(()) => self.lu(),
            Err(m) => {
                self.echelle = d.echelle * 100.0;
                self.boite = Some((tr("import_refuse").into(), vec![texte(&m)]));
            }
        }
    }

    fn lu(&mut self) {
        self.lecture += 1;
        self.echelle = self.document.as_ref().map_or(100.0, |d| d.echelle * 100.0);
        self.resultat = None;
        self.perime = false;
        self.refus.clear();
    }

    /// Les boîtes sont rattachées à la fenêtre : sans cela, Windows peut les
    /// cacher derrière elle, et l'application paraît bloquée.
    fn choisir_fichier(&mut self, choix: Choix, fenetre: &eframe::Frame) {
        match choix {
            Choix::Ouvrir => self.demander_ouverture(fenetre),
            Choix::Exporter => self.demander_export(fenetre),
        }
    }

    fn demander_ouverture(&mut self, fenetre: &eframe::Frame) {
        let mut d = rfd::FileDialog::new().set_parent(fenetre).set_title(tr("ouvrir_titre")).add_filter("SVG, DXF", &EXTENSIONS);
        if Path::new(&self.reglages.dossier).is_dir() {
            d = d.set_directory(&self.reglages.dossier);
        }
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
        // Échelle tapée mais pas encore appliquée (raccourci clavier).
        if self.document.as_ref().is_some_and(|d| d.echelle * 100.0 != self.echelle) {
            self.recharger(None);
        }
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
        self.curseur = self.resultat.as_ref().map_or(0, |r| r.parcours.mouvements);
        if suite == Suite::Exporter {
            self.choix = Some(Choix::Exporter);
        }
    }

    fn demander_export(&mut self, fenetre: &eframe::Frame) {
        let Some(defaut) = self.document.as_ref().map(|d| d.chemin.with_extension("gc")) else { return };
        let mut d = rfd::FileDialog::new()
            .set_parent(fenetre)
            .set_title(tr("export_titre"))
            .add_filter("G-code", &["gc", "gcode", "nc"])
            .set_file_name(defaut.file_name().unwrap_or_default().to_string_lossy());
        if let Some(p) = defaut.parent().filter(|p| p.is_dir()) {
            d = d.set_directory(p);
        }
        if let Some(chemin) = d.save_file() {
            self.exporter(&chemin);
        }
    }

    /// Fermeture demandée (croix, Alt+F4, Quitter) : les réglages sont écrits
    /// tout de suite, et un pilote graphique bloqué ne retient pas le programme.
    fn fermer(&mut self) {
        if !std::mem::replace(&mut self.fermeture, true) {
            self.enregistrer_reglages();
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(3));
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
                        ("duree", duree(s.duree)),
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
        let libre = self.calcul.is_none() && self.boite.is_none();
        let bouton = |ui: &mut egui::Ui, cle: &str, actif: bool, touche: Option<(Modifiers, Key)>| {
            let actif = actif && libre;
            ui.add_enabled(actif, egui::Button::new(tr(cle))).clicked()
                | (touche.is_some_and(|(m, k)| raccourci(k, m)) && actif)
        };
        ui.horizontal_wrapped(|ui| {
            if bouton(ui, "action_ouvrir", true, Some((Modifiers::COMMAND, Key::O))) {
                self.choix = Some(Choix::Ouvrir);
            }
            if bouton(ui, "action_recharger", self.document.is_some(), Some((Modifiers::NONE, Key::F5))) {
                self.recharger(None);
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
        let Some(d) = &mut self.document else {
            ui.weak(tr("invite"));
            return;
        };
        let mut echange = None;
        let n = d.calques.len();
        egui::Grid::new("calques").striped(true).spacing([8.0, 6.0]).show(ui, |ui| {
            for c in ["col_couleur", "col_actif", "col_vitesse", "col_puissance", "col_passes", "col_air"] {
                ui.strong(tr(c));
            }
            ui.end_row();
            for (i, c) in d.calques.iter_mut().enumerate() {
                let fond = couleur(&c.couleur);
                let encre = if clair(fond) { Color32::BLACK } else { Color32::WHITE };
                egui::Frame::new().fill(fond).inner_margin(4).show(ui, |ui| {
                    ui.label(RichText::new(&c.couleur).color(encre).monospace())
                });
                let nom = remplir(tr("couleur_absente"), &[("couleur", c.couleur.clone())]);
                ui.add_enabled_ui(c.present, |ui| ui.checkbox(&mut c.actif, "")).response.on_disabled_hover_text(nom);
                ui.add_enabled(c.present, DragValue::new(&mut c.vitesse).range(VITESSE.0..=VITESSE.1).max_decimals(0).speed(10).suffix(" mm/min"));
                ui.add_enabled(c.present, DragValue::new(&mut c.puissance).range(PUISSANCE.0..=PUISSANCE.1).max_decimals(1).speed(0.5).suffix(" %"));
                ui.add_enabled(c.present, DragValue::new(&mut c.passes).range(PASSES.0..=PASSES.1).speed(0.1));
                ui.add_enabled_ui(c.present, |ui| ui.checkbox(&mut c.air, ""));
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("⬆").small()).on_hover_text(tr("monter")).clicked() {
                        echange = Some((i - 1, i));
                    }
                    if ui.add_enabled(i + 1 < n, egui::Button::new("⬇").small()).on_hover_text(tr("descendre")).clicked() {
                        echange = Some((i, i + 1));
                    }
                });
                ui.end_row();
            }
        });
        if let Some((a, b)) = echange {
            d.calques.swap(a, b);
        }
        ui.weak(tr("ordre_aide"));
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
        egui::Grid::new("dessin").spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(tr("position_x"));
            ui.add(DragValue::new(&mut d.position.0).range(-10_000..=10_000).max_decimals(2).speed(0.5).suffix(" mm"));
            ui.end_row();
            ui.label(tr("position_y"));
            ui.add(DragValue::new(&mut d.position.1).range(-10_000..=10_000).max_decimals(2).speed(0.5).suffix(" mm"));
            ui.end_row();
            ui.label(tr("echelle"));
            let r = ui.add(DragValue::new(&mut self.echelle).range(0.1..=10_000.0).max_decimals(2).suffix(" %"));
            // Le fichier est relu à chaque échelle : une fois la saisie finie.
            if (r.lost_focus() || r.drag_stopped()) && self.echelle != d.echelle * 100.0 {
                relire = Some(d.unite_mm);
            }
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
            if ui.button(tr("coin")).clicked() {
                d.position = (0.0, 0.0);
            }
            if ui.button(tr("centrer")).clicked() {
                d.centrer(zone);
            }
        });
        if relire.is_some() {
            self.recharger(relire);
        }
    }

    fn panneau_machine(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        ui.heading(tr("groupe_machine"));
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
            ui.label(tr("etiquette_deplacement"));
            ui.add(DragValue::new(&mut m.vitesse_deplacement).range(1..=100_000).max_decimals(0).speed(10).suffix(" mm/min"));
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
                let large = (ui.available_width() - 190.0).max(100.0);
                ui.spacing_mut().slider_width = large;
                ui.add(egui::Slider::new(&mut self.curseur, 0..=r.parcours.mouvements).show_value(false));
                ui.checkbox(&mut self.deplacements, tr("voir_deplacements"));
            });
            let s = r.programme.stats;
            ui.label(remplir(
                tr("etat_parcours"),
                &[
                    ("coupe", format!("{:.0}", s.coupe)),
                    ("deplacement", format!("{:.0}", s.deplacement)),
                    ("duree", duree(s.duree)),
                ],
            ));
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
            Maj::Recherche(rx) => match rx.try_recv() {
                Ok(Some(d)) => self.maj = Maj::Proposee(d),
                Ok(None) => self.maj = Maj::Rien,
                Err(_) => {}
            },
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
        if matches!(self.maj, Maj::Rien | Maj::Recherche(_)) {
            return;
        }
        let mut suite = None;
        egui::TopBottomPanel::top("maj").show(ctx, |ui| {
            ui.horizontal(|ui| match &self.maj {
                Maj::Proposee(d) => {
                    ui.strong(remplir(tr("maj_disponible"), &[("version", d.version.clone())]));
                    if d.installable() {
                        if ui.button(tr("maj_installer")).clicked() {
                            let (tx, rx) = channel();
                            let (d, ctx) = (d.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                let _ = tx.send(d.installer());
                                ctx.request_repaint();
                            });
                            suite = Some(Maj::Installation(rx));
                        }
                    } else {
                        ui.hyperlink_to(tr("maj_page"), maj::PAGE);
                    }
                    if ui.button(tr("maj_plus_tard")).clicked() {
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

    fn boites(&mut self, ctx: &egui::Context) {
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
                ui.checkbox(&mut self.reglages.accueil, tr("accueil_montrer"));
                if maj::possible() {
                    ui.checkbox(&mut self.reglages.chercher_maj, tr("maj_verifier"));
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

    fn interface(&mut self, ctx: &egui::Context) {
        self.relever_calcul();
        let libre = self.calcul.is_none();
        let depose = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone().filter(|p| import::extension(p).is_some())));
        if let Some(p) = depose.filter(|_| libre && self.boite.is_none()) {
            self.ouvrir(&p);
        }

        self.bandeau_maj(ctx);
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
                (Some(r), _) => Contenu::Parcours(&r.parcours, self.curseur, self.deplacements),
                (None, Some(d)) => Contenu::Dessin(&self.dessin.0, &d.calques),
                _ => Contenu::Dessin(&self.dessin.0, &[]),
            };
            self.vue.montrer(ui, zone, contenu);
        });
        self.boites(ctx);
        if self.accueil.as_mut().is_some_and(|a| !a.montrer(ctx)) {
            self.accueil = None;
        }
        // Pas pendant une saisie ou un glissement.
        if ctx.memory(|m| m.focused().is_none()) && !ctx.input(|i| i.pointer.any_down()) {
            self.enregistrer_reglages();
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, fenetre: &mut eframe::Frame) {
        self.interface(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            self.fermer();
        } else if let Some(choix) = self.choix.take() {
            self.choisir_fichier(choix, fenetre);
        }
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.enregistrer_reglages();
    }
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
    }

    impl Banc {
        fn new(nom: &str) -> Self {
            let dossier = std::env::temp_dir().join(format!("gravcraft-app-{}-{nom}", std::process::id()));
            std::fs::create_dir_all(&dossier).unwrap();
            let ctx = egui::Context::default();
            let plaque = Path::new(env!("CARGO_MANIFEST_DIR")).join("exemples/plaque.svg");
            let app = App::new(&ctx, dossier.join("r.json"), Some(plaque));
            let mut b = Banc { ctx, app, dossier };
            b.image(vec![]);
            b
        }
        fn image(&mut self, events: Vec<Event>) {
            let entree = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
                events,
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
        for n in [0, 1, 50] {
            b.app.curseur = n;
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
        b.app.echelle = 200.0; // tapée, pas encore appliquée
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

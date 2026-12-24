//! « Publier GravCraft » : met la version dans Cargo.toml, lance les tests, enregistre
//! le commit et le tag, puis envoie le tout sur GitHub. GitHub Actions construit
//! ensuite les installeurs signés et la Release.
#![cfg_attr(windows, windows_subsystem = "windows")]

use eframe::egui::{self, Color32, RichText};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod suivi;
use suivi::{GitHub, JobState, Problem, Run, Sys};

// ---------------------------------------------------------------- versions

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
struct Version(u64, u64, u64);

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().trim_start_matches('v').split('.');
        let v = Version(
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        parts.next().is_none().then_some(v)
    }
    fn patch(self) -> Self {
        Version(self.0, self.1, self.2 + 1)
    }
    fn minor(self) -> Self {
        Version(self.0, self.1 + 1, 0)
    }
    fn major(self) -> Self {
        Version(self.0 + 1, 0, 0)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Position (début, fin) du numéro dans la première ligne `version = "…"`.
fn version_span(cargo_toml: &str) -> Option<(usize, usize)> {
    let mut offset = 0;
    for line in cargo_toml.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("version = \"") {
            let end = rest.find('"')?;
            let start = offset + "version = \"".len();
            return Some((start, start + end));
        }
        offset += line.len();
    }
    None
}

fn read_version(root: &Path) -> Result<(Version, String), String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("Lecture de Cargo.toml impossible : {e}"))?;
    let (start, end) = version_span(&text).ok_or("Ligne version introuvable dans Cargo.toml")?;
    let version = Version::parse(&text[start..end])
        .ok_or_else(|| format!("Version illisible dans Cargo.toml : {}", &text[start..end]))?;
    Ok((version, text))
}

fn with_version(text: &str, version: Version) -> Option<String> {
    let (start, end) = version_span(text)?;
    Some(format!("{}{}{}", &text[..start], version, &text[end..]))
}

/// Dossier du projet GravCraft : celui de l'exe, du dossier courant, ou un parent.
fn find_root() -> Option<PathBuf> {
    let mut starts = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        starts.extend(exe.parent().map(Path::to_path_buf));
    }
    starts.extend(std::env::current_dir().ok());
    starts.into_iter().find_map(|start| {
        start.ancestors().find(|dir| {
            std::fs::read_to_string(dir.join("Cargo.toml"))
                .map(|t| t.lines().any(|l| l.trim() == "name = \"gravcraft\""))
                .unwrap_or(false)
        }).map(Path::to_path_buf)
    })
}

// ---------------------------------------------------------------- systèmes

/// Systèmes pour lesquels GitHub construit les installeurs (fichier publication.json,
/// lu par .github/workflows/release.yml via scripts/matrice.py).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Systems {
    windows: bool,
    linux: bool,
    macos: bool,
}

const SYSTEMS_FILE: &str = "publication.json";

impl Default for Systems {
    fn default() -> Self {
        // macOS décoché par défaut : GitHub manque souvent de machines Apple Silicon.
        Systems { windows: true, linux: true, macos: false }
    }
}

impl Systems {
    /// Lecture tolérante de publication.json : une valeur absente garde son défaut.
    fn parse(text: &str) -> Self {
        let flag = |name: &str, default: bool| {
            let key = format!("\"{name}\"");
            text.find(&key)
                .map(|i| text[i + key.len()..].trim_start().trim_start_matches(':').trim_start())
                .map(|rest| if rest.starts_with("true") { true } else if rest.starts_with("false") { false } else { default })
                .unwrap_or(default)
        };
        let d = Systems::default();
        Systems { windows: flag("windows", d.windows), linux: flag("linux", d.linux), macos: flag("macos", d.macos) }
    }

    fn to_json(self) -> String {
        format!(
            "{{\n  \"windows\": {},\n  \"linux\": {},\n  \"macos\": {}\n}}\n",
            self.windows, self.linux, self.macos
        )
    }

    fn read(root: &Path) -> Self {
        std::fs::read_to_string(root.join(SYSTEMS_FILE)).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    fn without(mut self, system: Sys) -> Self {
        match system {
            Sys::Windows => self.windows = false,
            Sys::Linux => self.linux = false,
            Sys::MacOs => self.macos = false,
        }
        self
    }

    fn names(self) -> Vec<&'static str> {
        [(self.windows, "Windows"), (self.linux, "Linux"), (self.macos, "macOS")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect()
    }
}

// ---------------------------------------------------------------- commandes

fn command(root: &Path, program: &str, args: &[&str]) -> Command {
    let mut command = Command::new(program);
    command.current_dir(root).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

/// Lance une commande ; en cas d'échec, renvoie la fin de sa sortie.
fn run(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let output = command(root, program, args)
        .output()
        .map_err(|e| format!("{program} introuvable : {e}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if output.status.success() {
        Ok(text)
    } else {
        Err(format!("{program} {} a échoué :\n{}", args.join(" "), tail(&text, 40)))
    }
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

fn tag_exists(root: &Path, tag: &str) -> bool {
    let local = run(root, "git", &["tag", "-l", tag]).map(|o| !o.trim().is_empty()).unwrap_or(false);
    let remote = run(root, "git", &["ls-remote", "--tags", "origin", &format!("refs/tags/{tag}")])
        .map(|o| !o.trim().is_empty())
        .unwrap_or(false);
    local || remote
}

fn changed_files(root: &Path) -> Option<usize> {
    run(root, "git", &["status", "--porcelain"])
        .ok()
        .map(|o| o.lines().filter(|l| !l.trim().is_empty()).count())
}

// ---------------------------------------------------------------- contrôle des versions

/// Plus grande version parmi des noms de tags (« v0.17.1 », « refs/tags/v0.17.1 »).
fn highest_tag<'a>(tags: impl Iterator<Item = &'a str>) -> Option<Version> {
    tags.filter_map(|t| t.trim().rsplit('/').next()?.strip_prefix('v').and_then(Version::parse))
        .fold(None, |best, v| match best {
            Some(b) if b >= v => Some(b),
            _ => Some(v),
        })
}

/// Tags de version sur GitHub (`git ls-remote`, sans rien modifier sur ce PC).
fn remote_tags(root: &Path) -> Result<Option<Version>, String> {
    let out = run(root, "git", &["ls-remote", "--tags", "--refs", "origin", "refs/tags/v*"])?;
    Ok(highest_tag(out.lines().filter_map(|l| l.split('\t').nth(1))))
}

/// Première version de historique.txt, avec son libellé anglais s'il y en a un.
fn history_head(text: &str) -> Option<(Version, Option<String>)> {
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let (version, fields) = line.split_once('\t').unwrap_or((line, ""));
    let version = Version::parse(version.trim())?;
    let english = fields.split('\t').find_map(|f| f.strip_prefix("en: ")).map(|l| l.trim().to_string());
    Some((version, english.filter(|l| !l.is_empty())))
}

#[derive(Clone, Debug, PartialEq)]
enum Remote {
    /// Lecture de GitHub en cours.
    Pending,
    Unreachable(String),
    Found(Option<Version>),
}

/// Ce que disent les différentes sources sur la version.
#[derive(Clone, Debug)]
struct VersionFacts {
    cargo: Option<Version>,
    history: Option<(Version, Option<String>)>,
    local_tag: Option<Version>,
    remote: Remote,
}

/// Bilan : dernière version publiée, numéro proposé et incohérences relevées.
#[derive(Clone, Debug, PartialEq)]
struct VersionCheck {
    published: Option<Version>,
    proposed: Version,
    /// Libellé anglais de historique.txt pour la version proposée.
    label: Option<String>,
    warnings: Vec<String>,
}

fn version_facts(root: &Path, remote: Remote) -> VersionFacts {
    VersionFacts {
        cargo: read_version(root).ok().map(|(v, _)| v),
        history: std::fs::read_to_string(root.join(HISTORY_FILE)).ok().as_deref().and_then(history_head),
        local_tag: run(root, "git", &["tag", "-l", "v*"]).ok().as_deref().and_then(|o| highest_tag(o.lines())),
        remote,
    }
}

fn analyse(f: &VersionFacts) -> VersionCheck {
    let remote = match &f.remote {
        Remote::Found(v) => *v,
        _ => None,
    };
    let published = match (f.local_tag, remote) {
        (Some(l), Some(r)) => Some(if l >= r { l } else { r }),
        (l, r) => l.or(r),
    };
    // Une version préparée (Cargo.toml en avance sur le dernier tag) est proposée telle quelle.
    let proposed = match (published, f.cargo) {
        (Some(p), Some(c)) if c > p => c,
        (Some(p), _) => p.patch(),
        (None, Some(c)) => c,
        (None, None) => Version(0, 1, 0),
    };
    let mut warnings = Vec::new();
    match (&f.remote, f.local_tag) {
        (Remote::Unreachable(e), _) => warnings.push(format!(
            "GitHub injoignable : seuls les tags de ce PC sont comparés. ({})",
            e.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
        )),
        (Remote::Found(Some(r)), l) if l.map_or(true, |l| l < *r) => warnings.push(format!(
            "GitHub a déjà v{r}, que ce PC n'a pas{} : lancez « git fetch --tags » pour le récupérer.",
            l.map(|l| format!(" (dernier tag local : v{l})")).unwrap_or_default()
        )),
        (Remote::Found(r), Some(l)) if r.map_or(true, |r| l > r) => warnings.push(format!(
            "Le tag v{l} existe sur ce PC mais pas sur GitHub : envoyez-le (git push origin v{l}) ou supprimez-le (git tag -d v{l})."
        )),
        _ => {}
    }
    match (f.cargo, published) {
        (None, _) => warnings.push("Version illisible dans Cargo.toml.".into()),
        (Some(c), Some(p)) if c < p => warnings.push(format!(
            "Cargo.toml indique {c}, en retard sur la dernière version publiée {p} : il passera à la version choisie."
        )),
        (Some(c), Some(p)) if c > p && ![p.patch(), p.minor(), p.major()].contains(&c) => warnings.push(format!(
            "Cargo.toml indique {c} : des numéros sont sautés depuis {p}, vérifiez."
        )),
        _ => {}
    }
    let mut label = None;
    match &f.history {
        None => warnings.push("historique.txt est vide ou illisible.".into()),
        Some((h, l)) if *h == proposed => {
            label = l.clone();
            if l.is_none() {
                warnings.push(format!("La ligne {h} de historique.txt n'a pas de libellé anglais (« en: »)."));
            }
        }
        Some((h, _)) if Some(*h) == published => warnings.push(format!(
            "historique.txt n'a pas encore de ligne pour {proposed} : le libellé saisi y sera ajouté, sans traductions."
        )),
        Some((h, _)) if published.is_some_and(|p| *h < p) => warnings.push(format!(
            "historique.txt s'arrête à {h} alors que {} est publiée.",
            published.unwrap()
        )),
        Some((h, _)) => warnings.push(format!(
            "historique.txt commence par {h}, mais Cargo.toml indique {} : mettez-les d'accord.",
            f.cargo.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
        )),
    }
    VersionCheck { published, proposed, label, warnings }
}

// ---------------------------------------------------------------- publication

const STEPS: [&str; 4] = [
    "Version dans Cargo.toml",
    "Tests (quelques minutes)",
    "Enregistrement (commit et tag)",
    "Envoi sur GitHub",
];

enum Message {
    Step(usize),
    Done,
    Failed(usize, String),
}

/// Fichier d'historique des versions, embarqué dans GravCraft (fenêtre « ? »).
const HISTORY_FILE: &str = "historique.txt";

/// Ajoute « version<TAB>libellé » en tête de l'historique (remplace une ligne de même version).
/// Met « version<TAB>libellé » en tête de historique.txt. Si la version y est
/// déjà avec ses traductions (« en: …<TAB>fr: … »), cette ligne est gardée telle
/// quelle : le libellé saisi ne la remplace pas.
fn with_history_entry(text: &str, version: Version, label: &str) -> String {
    let version = version.to_string();
    let same_version = |line: &str| line.split('\t').next().map(str::trim) == Some(version.as_str());
    let translated = text
        .lines()
        .find(|line| same_version(line) && line.split('\t').skip(1).any(|field| field.starts_with("en: ")));
    let mut out = match translated {
        Some(line) => format!("{}\n", line.trim_end()),
        None => {
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{version}\t{label}\n")
        }
    };
    for line in text.lines() {
        if line.trim().is_empty() || same_version(line) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Historique des versions en anglais, affiché sur GitHub (généré depuis historique.txt).
const CHANGELOG_FILE: &str = "CHANGELOG.md";
const REPO_URL: &str = "https://github.com/erwanyves/gravcraft";

/// Libellé anglais d'une ligne d'historique (« en: … »), sinon le libellé sans langue.
fn english_label(fields: &str) -> &str {
    let mut plain = None;
    for field in fields.split('\t').map(str::trim).filter(|f| !f.is_empty()) {
        match field.split_once(": ") {
            Some(("en", text)) => return text.trim(),
            Some((code, _)) if matches!(code, "fr" | "de" | "es" | "it") => {}
            _ => plain = plain.or(Some(field)),
        }
    }
    plain.unwrap_or("")
}

/// CHANGELOG.md : une section par version (la plus récente en tête), libellé anglais,
/// lien vers la Release et date de publication quand elle est connue.
fn changelog(history: &str, dates: &HashMap<String, String>) -> String {
    let mut out = format!(
        "# Changelog\n\nAll versions of GravCraft, newest first. Installers are on the [Releases]({REPO_URL}/releases) page.\n\n\
         <!-- Generated from historique.txt by \"Publier GravCraft\" (or publier.bat) at each release: do not edit by hand. -->\n"
    );
    for line in history.lines() {
        let Some((version, fields)) = line.split_once('\t') else { continue };
        let version = version.trim();
        if version.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## [{version}]({REPO_URL}/releases/tag/v{version})"));
        if let Some(date) = dates.get(version) {
            out.push_str(&format!(" \u{2013} {date}"));
        }
        out.push_str(&format!("\n\n{}\n", english_label(fields)));
    }
    out
}

/// Date (AAAA-MM-JJ) de chaque tag de version, sans le « v ».
fn tag_dates(root: &Path) -> HashMap<String, String> {
    run(root, "git", &["for-each-ref", "refs/tags/v*", "--format=%(refname:short) %(creatordate:short)"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(tag, date)| (tag.trim_start_matches('v').to_string(), date.trim().to_string()))
        .collect()
}

/// Date du jour (UTC), AAAA-MM-JJ.
fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    // Jours depuis 1970 → date civile (algorithme de H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn publish(root: PathBuf, version: Version, label: String, systems: Systems, tx: Sender<Message>, ctx: egui::Context) {
    let send = |m: Message| {
        let _ = tx.send(m);
        ctx.request_repaint();
    };
    let tag = format!("v{version}");

    // 0. Workflows déposés hors de .github : on les range.
    let pending = root.join("workflows-a-deplacer");
    if let Ok(entries) = std::fs::read_dir(&pending) {
        let target = root.join(".github").join("workflows");
        let _ = std::fs::create_dir_all(&target);
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "yml") {
                let _ = std::fs::copy(&path, target.join(entry.file_name()))
                    .and_then(|_| std::fs::remove_file(&path));
            }
        }
    }

    // 1. Version (et systèmes cochés, enregistrés avec elle)
    send(Message::Step(0));
    if let Err(e) = std::fs::write(root.join(SYSTEMS_FILE), systems.to_json()) {
        return send(Message::Failed(0, format!("Écriture de {SYSTEMS_FILE} impossible : {e}")));
    }
    let original = match read_version(&root) {
        Ok((_, text)) => text,
        Err(e) => return send(Message::Failed(0, e)),
    };
    let updated = with_version(&original, version).expect("version déjà lue");
    if let Err(e) = std::fs::write(root.join("Cargo.toml"), &updated) {
        return send(Message::Failed(0, format!("Écriture de Cargo.toml impossible : {e}")));
    }
    // Historique affiché dans l'aide de GravCraft : la nouvelle version en tête.
    let history_path = root.join(HISTORY_FILE);
    let history = std::fs::read_to_string(&history_path).ok();
    if let Err(e) = std::fs::write(&history_path, with_history_entry(history.as_deref().unwrap_or(""), version, &label)) {
        let _ = std::fs::write(root.join("Cargo.toml"), &original);
        return send(Message::Failed(0, format!("Écriture de {HISTORY_FILE} impossible : {e}")));
    }
    // Le même historique, en anglais, pour GitHub.
    let changelog_path = root.join(CHANGELOG_FILE);
    let old_changelog = std::fs::read_to_string(&changelog_path).ok();
    let history_now = std::fs::read_to_string(&history_path).unwrap_or_default();
    let mut dates = tag_dates(&root);
    dates.insert(version.to_string(), today());
    let _ = std::fs::write(&changelog_path, changelog(&history_now, &dates));
    let restore = || {
        let _ = std::fs::write(root.join("Cargo.toml"), &original);
        match &old_changelog {
            Some(text) => { let _ = std::fs::write(&changelog_path, text); }
            None => { let _ = std::fs::remove_file(&changelog_path); }
        }
        let _ = run(&root, "git", &["checkout", "--", "Cargo.lock"]);
        match &history {
            Some(text) => { let _ = std::fs::write(&history_path, text); }
            None => { let _ = std::fs::remove_file(&history_path); }
        }
    };

    // 2. Tests
    send(Message::Step(1));
    match command(&root, "cargo", &["test", "--release"]).output() {
        Ok(output) => {
            let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
            log.push_str(&String::from_utf8_lossy(&output.stderr));
            let _ = std::fs::write(root.join("publier.log"), &log);
            if !output.status.success() {
                restore();
                return send(Message::Failed(
                    1,
                    format!("Les tests échouent : rien n'est publié.\n\n{}", tail(&log, 40)),
                ));
            }
        }
        Err(e) => {
            restore();
            return send(Message::Failed(1, format!("cargo introuvable : {e}")));
        }
    }

    // 3. Commit et tag
    send(Message::Step(2));
    let staged = run(&root, "git", &["add", "-A"]).and_then(|_| {
        let nothing = command(&root, "git", &["diff", "--cached", "--quiet"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if nothing {
            Ok(String::new())
        } else {
            run(&root, "git", &["commit", "-q", "-m", &format!("GravCraft {version}")])
        }
    });
    if let Err(e) = staged.and_then(|_| run(&root, "git", &["tag", "-a", &tag, "-m", &label])) {
        return send(Message::Failed(2, e));
    }

    // 4. Envoi
    send(Message::Step(3));
    if let Err(e) = run(&root, "git", &["push", "-q", "origin", "HEAD"])
        .and_then(|_| run(&root, "git", &["push", "-q", "origin", &tag]))
    {
        return send(Message::Failed(
            3,
            format!("{e}\n\nLe commit et le tag {tag} sont enregistrés sur ce PC : relancez simplement l'envoi avec\ngit push origin HEAD {tag}"),
        ));
    }
    send(Message::Done);
}

// ---------------------------------------------------------------- suivi sur GitHub

/// Attente d'une machine au-delà de laquelle un système est signalé comme bloqué.
const STUCK_AFTER: Duration = Duration::from_secs(10 * 60);

/// Relance la publication de `tag` sans `without` : enregistre publication.json, déplace
/// le tag sur ce nouveau commit (mêmes notes de version) et le renvoie sur GitHub.
fn republish(root: &Path, tag: &str, without: Sys) -> Result<(), String> {
    let notes = run(root, "git", &["for-each-ref", &format!("refs/tags/{tag}"), "--format=%(contents)"])?;
    if notes.trim().is_empty() {
        return Err(format!("Le tag {tag} est introuvable sur ce PC."));
    }
    let head = run(root, "git", &["rev-parse", "HEAD"])?;
    let tagged = run(root, "git", &["rev-parse", &format!("{tag}^{{commit}}")])?;
    if head.trim() != tagged.trim() {
        return Err(format!(
            "Des commits ont été ajoutés après {tag} : publiez plutôt une nouvelle version."
        ));
    }
    let systems = Systems::read(root).without(without);
    if systems.names().is_empty() {
        return Err(format!("Sans {}, il ne reste aucun système à construire.", without.name()));
    }
    std::fs::write(root.join(SYSTEMS_FILE), systems.to_json())
        .map_err(|e| format!("Écriture de {SYSTEMS_FILE} impossible : {e}"))?;
    run(root, "git", &["add", "--", SYSTEMS_FILE])?;
    let unchanged = command(root, "git", &["diff", "--cached", "--quiet", "--", SYSTEMS_FILE])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !unchanged {
        let message = format!("Publication de {tag} sans {}", without.name());
        run(root, "git", &["commit", "-q", "-m", &message, "--", SYSTEMS_FILE])?;
    }
    run(root, "git", &["tag", "-f", "-a", tag, "-m", notes.trim()])?;
    run(root, "git", &["push", "-q", "origin", "HEAD"])?;
    run(root, "git", &["push", "-q", "-f", "origin", tag])?;
    Ok(())
}

enum WatchMsg {
    Connected(Arc<GitHub>),
    /// Constructions antérieures au complément lancé : à ignorer.
    Skip(Vec<u64>),
    /// Le complément n'a pas pu être lancé.
    NotStarted(String),
    Run(u64, Option<Run>),
    Error(u64, String),
    Republished(u64, Sys, Result<Option<String>, String>),
    Cancelled(Result<(), String>),
}

enum Alert {
    /// Problème signalé ; l'utilisateur choisit.
    Ask(Problem),
    /// Relance ou annulation en cours.
    Busy(String),
}

struct Watch {
    root: PathBuf,
    tag: String,
    github: Option<Arc<GitHub>>,
    run: Option<Run>,
    error: Option<String>,
    note: Option<String>,
    skip: Vec<u64>,
    /// Complément d'une version déjà publiée : systèmes ajoutés.
    completing: Option<Vec<Sys>>,
    queued_since: HashMap<Sys, Instant>,
    snoozed: HashMap<Sys, Instant>,
    busy: Option<String>,
    stopped: bool,
    generation: Arc<AtomicU64>,
    tx: Sender<WatchMsg>,
    rx: Receiver<WatchMsg>,
}

fn watch_loop(github: Arc<GitHub>, tag: String, completing: bool, skip: Vec<u64>, generation: Arc<AtomicU64>, me: u64, tx: Sender<WatchMsg>, ctx: egui::Context) {
    let alive = || generation.load(Ordering::SeqCst) == me;
    let mut failures = 0u32;
    while alive() {
        // Complément : lancé sur main, il n'est pas rattaché au tag.
        let (finished, wait) = match github.latest_run((!completing).then_some(tag.as_str()), &skip) {
            Ok(run) => {
                failures = 0;
                let finished = run.as_ref().is_some_and(|r| r.state.finished());
                let _ = tx.send(WatchMsg::Run(me, run));
                (finished, github.poll_interval())
            }
            Err(e) => {
                // Un raté isolé est courant : on réessaie vite, sans alarmer.
                failures += 1;
                let wait = Duration::from_secs(15).min(github.poll_interval());
                if failures >= 3 {
                    let _ = tx.send(WatchMsg::Error(
                        me,
                        format!("{e} Nouvel essai dans {} s ; la construction continue sur GitHub.", wait.as_secs()),
                    ));
                }
                (false, wait)
            }
        };
        ctx.request_repaint();
        if finished {
            return;
        }
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if !alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

impl Watch {
    fn start(root: PathBuf, tag: String, completing: Option<Vec<Sys>>, ctx: &egui::Context) -> Self {
        let (tx, rx) = channel();
        let watch = Watch {
            root: root.clone(),
            tag: tag.clone(),
            github: None,
            run: None,
            error: None,
            note: None,
            skip: Vec::new(),
            completing: completing.clone(),
            queued_since: HashMap::new(),
            snoozed: HashMap::new(),
            busy: None,
            stopped: false,
            generation: Arc::new(AtomicU64::new(0)),
            tx: tx.clone(),
            rx,
        };
        let (generation, ctx) = (watch.generation.clone(), ctx.clone());
        let is_completion = completing.is_some();
        std::thread::spawn(move || {
            let github = Arc::new(GitHub::connect(&root));
            let _ = tx.send(WatchMsg::Connected(github.clone()));
            let mut skip = Vec::new();
            if let Some(systems) = completing {
                let started = github.run_ids().and_then(|ids| {
                    github.dispatch_completion(&tag, &systems)?;
                    Ok(ids)
                });
                match started {
                    Ok(ids) => {
                        skip = ids;
                        let _ = tx.send(WatchMsg::Skip(skip.clone()));
                    }
                    Err(e) => {
                        let _ = tx.send(WatchMsg::NotStarted(e));
                        ctx.request_repaint();
                        return;
                    }
                }
            }
            watch_loop(github, tag, is_completion, skip, generation, 0, tx, ctx);
        });
        watch
    }

    /// Repart sur une nouvelle lecture (après une relance), l'ancienne boucle s'arrête.
    fn restart(&mut self, ctx: &egui::Context) {
        let me = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(github) = self.github.clone() else { return };
        self.run = None;
        self.error = None;
        self.queued_since.clear();
        self.snoozed.clear();
        let (tag, skip, generation, tx, ctx) =
            (self.tag.clone(), self.skip.clone(), self.generation.clone(), self.tx.clone(), ctx.clone());
        let completing = self.completing.is_some();
        std::thread::spawn(move || watch_loop(github, tag, completing, skip, generation, me, tx, ctx));
    }

    fn stop(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.rx.try_recv() {
            let current = self.generation.load(Ordering::SeqCst);
            match message {
                WatchMsg::Connected(github) => self.github = Some(github),
                WatchMsg::Skip(ids) => self.skip = ids,
                WatchMsg::NotStarted(e) => {
                    self.stop();
                    self.stopped = true;
                    self.note = Some(format!(
                        "Complément non lancé : {e}\nVous pouvez le lancer depuis la page Actions : « Installers » › « Run workflow », branche main, tag = {}, systemes = macos, cocher completer.",
                        self.tag
                    ));
                }
                WatchMsg::Run(g, run) if g == current => {
                    self.error = None;
                    if let Some(run) = &run {
                        for system in Sys::ALL {
                            match run.job(system).map(|j| j.state) {
                                Some(JobState::Queued) => {
                                    self.queued_since.entry(system).or_insert_with(Instant::now);
                                }
                                _ => {
                                    self.queued_since.remove(&system);
                                }
                            }
                        }
                    }
                    self.run = run;
                }
                WatchMsg::Error(g, e) if g == current => self.error = Some(e),
                WatchMsg::Run(..) | WatchMsg::Error(..) => {}
                WatchMsg::Republished(old, system, result) => {
                    self.busy = None;
                    match result {
                        Ok(warning) => {
                            self.skip.push(old);
                            let mut note = format!("{} relancé sans {} : GitHub reconstruit les autres systèmes.", self.tag, system.name());
                            if let Some(w) = warning {
                                note.push_str(&format!("\n{w}"));
                            }
                            self.note = Some(note);
                            self.restart(ctx);
                        }
                        Err(e) => self.note = Some(format!("La relance a échoué : {e}")),
                    }
                }
                WatchMsg::Cancelled(result) => {
                    self.busy = None;
                    match result {
                        Ok(()) => {
                            self.stop();
                            self.stopped = true;
                            self.note = Some(format!(
                                "Construction annulée : rien n'est publié. Le tag {} reste sur GitHub ; la prochaine version pourra le dépasser.",
                                self.tag
                            ));
                        }
                        Err(e) => self.note = Some(e),
                    }
                }
            }
        }
    }

    fn alert(&self) -> Option<Alert> {
        if let Some(busy) = &self.busy {
            return Some(Alert::Busy(busy.clone()));
        }
        if self.stopped {
            return None;
        }
        let run = self.run.as_ref()?;
        let problem = suivi::problem(
            run,
            |s| self.queued_since.get(&s).map(Instant::elapsed).unwrap_or_default(),
            STUCK_AFTER,
        )?;
        let snoozed = matches!(problem, Problem::Stuck(_))
            && self.snoozed.get(&problem.system()).is_some_and(|until| Instant::now() < *until);
        (!snoozed).then_some(Alert::Ask(problem))
    }

    fn continue_without(&mut self, system: Sys, ctx: &egui::Context) {
        let (Some(github), Some(run)) = (self.github.clone(), self.run.as_ref()) else { return };
        let (old, running) = (run.id, !run.state.finished());
        self.busy = Some(format!("Relance sans {}…", system.name()));
        self.note = None;
        let (root, tag, tx, ctx) = (self.root.clone(), self.tag.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut warning = None;
            if running {
                if let Err(e) = github.cancel(old) {
                    warning = Some(format!("L'ancienne construction n'a pas pu être annulée ({e}). Annulez-la sur la page Actions."));
                }
            }
            let result = republish(&root, &tag, system).map(|_| warning);
            let _ = tx.send(WatchMsg::Republished(old, system, result));
            ctx.request_repaint();
        });
    }

    fn cancel_all(&mut self, ctx: &egui::Context) {
        let (Some(github), Some(run)) = (self.github.clone(), self.run.as_ref()) else { return };
        let id = run.id;
        self.busy = Some("Annulation…".into());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(WatchMsg::Cancelled(github.cancel(id)));
            ctx.request_repaint();
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let red = Color32::from_rgb(200, 60, 60);
        let green = Color32::from_rgb(60, 150, 90);
        ui.horizontal(|ui| {
            let title = match &self.completing {
                Some(systems) => format!(
                    "Complément de {} avec {} sur GitHub",
                    self.tag,
                    systems.iter().map(|s| s.name()).collect::<Vec<_>>().join(", ")
                ),
                None => format!("Construction de {} sur GitHub", self.tag),
            };
            ui.label(RichText::new(title).strong());
            let url = self.run.as_ref().map(|r| r.url.clone()).filter(|u| !u.is_empty())
                .or_else(|| self.github.as_ref().map(|g| g.actions_url()));
            if let Some(url) = url {
                ui.hyperlink_to("ouvrir", url);
            }
        });
        let Some(github) = self.github.clone() else {
            ui.weak("Connexion à GitHub…");
            return;
        };
        match &self.run {
            None if !self.stopped => {
                ui.weak("En attente du démarrage de la construction…");
            }
            None => {}
            Some(run) => {
                for system in Sys::ALL {
                    let (text, color) = match run.job(system).map(|j| j.state) {
                        None if run.jobs.iter().any(|j| j.system.is_some()) => {
                            let text = if self.completing.is_some() { "déjà publié ou non demandé" } else { "non demandé" };
                            (text.to_string(), ui.visuals().weak_text_color())
                        }
                        None => ("…".to_string(), ui.visuals().weak_text_color()),
                        Some(JobState::Queued) => {
                            let minutes = self.queued_since.get(&system).map(|t| t.elapsed().as_secs() / 60).unwrap_or(0);
                            (format!("en attente d'une machine ({minutes} min)"), ui.visuals().text_color())
                        }
                        Some(JobState::Running) => ("construction en cours".into(), ui.visuals().strong_text_color()),
                        Some(JobState::Success) => ("✔ prêt".into(), green),
                        Some(JobState::Failed) => ("✖ échec".into(), red),
                        Some(JobState::Cancelled) => ("annulé".into(), red),
                        Some(JobState::Skipped) => ("ignoré".into(), ui.visuals().weak_text_color()),
                    };
                    ui.label(RichText::new(format!("{:<8}  {text}", system.name())).color(color));
                }
                let release = match (run.release_job().map(|j| j.state), run.state) {
                    (Some(JobState::Success), _) => None,
                    (Some(JobState::Running), _) => Some("Release : publication en cours".to_string()),
                    (_, s) if s.finished() => Some("Release : non publiée".to_string()),
                    _ => Some("Release : attend les installeurs".to_string()),
                };
                match release {
                    None => {
                        ui.label(RichText::new(format!("✔ GravCraft {} est publié.", self.tag)).strong().color(green));
                        ui.hyperlink_to("Voir la Release", github.release_url(&self.tag));
                    }
                    Some(text) => {
                        ui.label(text);
                    }
                }
                if run.state == JobState::Failed && self.alert().is_none() && !self.stopped {
                    ui.colored_label(red, "La construction a échoué : voir le détail sur GitHub.");
                }
            }
        }
        if let Some(error) = &self.error {
            ui.colored_label(red, error);
        }
        if let Some(note) = &self.note {
            ui.label(note);
        }

        match self.alert() {
            Some(Alert::Busy(text)) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(text);
                });
            }
            Some(Alert::Ask(problem)) => {
                let system = problem.system();
                let others = self.run.as_ref().is_some_and(|r| {
                    r.jobs.iter().any(|j| j.system.is_some_and(|s| s != system))
                });
                egui::Frame::group(ui.style())
                    .fill(ui.visuals().faint_bg_color)
                    .stroke(egui::Stroke::new(1.5_f32, red))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let message = match problem {
                            Problem::Stuck(s) => format!(
                                "{} attend une machine GitHub depuis plus de {} minutes : la publication est bloquée.",
                                s.name(),
                                STUCK_AFTER.as_secs() / 60
                            ),
                            Problem::Failed(s) => format!("La construction {} a échoué : rien ne sera publié.", s.name()),
                        };
                        ui.label(RichText::new(message).strong());
                        ui.horizontal_wrapped(|ui| {
                            if others && ui.button(format!("Poursuivre sans {}", system.name())).clicked() {
                                self.continue_without(system, ctx);
                            }
                            if matches!(problem, Problem::Stuck(_)) && ui.button("Attendre encore 10 min").clicked() {
                                self.snoozed.insert(system, Instant::now() + STUCK_AFTER);
                            }
                            let can_cancel = github.can_cancel()
                                && self.run.as_ref().is_some_and(|r| !r.state.finished());
                            if can_cancel && ui.button("Tout annuler").clicked() {
                                self.cancel_all(ctx);
                            }
                        });
                        if others {
                            ui.weak(format!(
                                "« Poursuivre » annule cette construction, décoche {} et relance {} sur les autres systèmes (20 minutes environ).",
                                system.name(),
                                self.tag
                            ));
                        }
                        if !github.can_cancel() {
                            ui.weak("Aucun identifiant GitHub trouvé sur ce PC : l'ancienne construction devra être annulée depuis la page Actions.");
                        }
                    });
            }
            None => {}
        }
    }
}

// ---------------------------------------------------------------- interface

enum State {
    Ready,
    Running { step: usize, started: Instant },
    Done,
    Failed { step: usize, error: String },
}

struct App {
    root: Option<PathBuf>,
    current: Result<Version, String>,
    changes: Option<usize>,
    version: String,
    label: String,
    systems: Systems,
    problem: Option<String>,
    state: State,
    rx: Option<Receiver<Message>>,
    watch: Option<Watch>,
    /// Contrôle des versions (tags locaux et GitHub, Cargo.toml, historique.txt).
    versions: Option<VersionCheck>,
    versions_rx: Option<Receiver<VersionCheck>>,
}

impl App {
    fn new() -> Self {
        let root = find_root();
        let mut app = App {
            root,
            current: Err(String::new()),
            changes: None,
            version: String::new(),
            label: String::new(),
            systems: Systems::default(),
            problem: None,
            state: State::Ready,
            rx: None,
            watch: None,
            versions: None,
            versions_rx: None,
        };
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        let Some(root) = self.root.clone() else {
            self.current = Err("Dossier du projet GravCraft introuvable : placez « Publier GravCraft.exe » dans le dossier gravcraft.".into());
            return;
        };
        let root = &root;
        self.current = read_version(root).map(|(v, _)| v);
        self.changes = changed_files(root);
        self.systems = Systems::read(root);
        // D'abord ce PC (immédiat), puis GitHub en arrière-plan.
        self.version.clear();
        self.versions = None;
        let facts = version_facts(root, Remote::Pending);
        self.apply_versions(analyse(&facts));
        let (tx, rx) = channel();
        self.versions_rx = Some(rx);
        let root = root.clone();
        std::thread::spawn(move || {
            let remote = match remote_tags(&root) {
                Ok(v) => Remote::Found(v),
                Err(e) => Remote::Unreachable(e),
            };
            let _ = tx.send(analyse(&VersionFacts { remote, ..facts }));
        });
    }

    /// Met le numéro (et le libellé anglais de historique.txt) proposés, sauf s'ils ont été modifiés à la main.
    fn apply_versions(&mut self, check: VersionCheck) {
        let previous = self.versions.as_ref();
        if self.version.is_empty() || previous.is_some_and(|p| self.version == p.proposed.to_string()) {
            self.version = check.proposed.to_string();
        }
        let previous_label = previous.and_then(|p| p.label.clone()).unwrap_or_default();
        if self.label.trim().is_empty() || self.label == previous_label {
            self.label = check.label.clone().unwrap_or_default();
        }
        self.versions = Some(check);
    }

    /// Dernière version publiée (tag), à défaut celle de Cargo.toml.
    fn published(&self) -> Option<Version> {
        self.versions.as_ref().and_then(|v| v.published).or(self.current.as_ref().ok().copied())
    }

    /// Contrôles avant publication ; `None` si tout est bon.
    fn check(&self) -> Option<String> {
        let root = self.root.as_ref()?;
        let current = self.current.as_ref().ok()?;
        let Some(version) = Version::parse(&self.version) else {
            return Some("Numéro de version invalide (format attendu : 1.2.3).".into());
        };
        if let Some(published) = self.versions.as_ref().and_then(|v| v.published) {
            if version <= published {
                return Some(format!("La nouvelle version doit être supérieure à {published}, déjà publiée."));
            }
        }
        if version < *current {
            return Some(format!("La nouvelle version ne peut pas être inférieure à celle de Cargo.toml ({current})."));
        }
        if self.label.trim().is_empty() {
            return Some("Indiquez un libellé : il apparaît dans la Release et dans le bandeau de mise à jour.".into());
        }
        if self.systems.names().is_empty() {
            return Some("Cochez au moins un système.".into());
        }
        if tag_exists(root, &format!("v{version}")) {
            return Some(format!("La version v{version} existe déjà."));
        }
        None
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.problem = self.check();
        if self.problem.is_some() {
            return;
        }
        let (Some(root), Some(version)) = (self.root.clone(), Version::parse(&self.version)) else {
            return;
        };
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.state = State::Running { step: 0, started: Instant::now() };
        let label = self.label.split_whitespace().collect::<Vec<_>>().join(" ");
        let systems = self.systems;
        let ctx = ctx.clone();
        std::thread::spawn(move || publish(root, version, label, systems, tx, ctx));
    }

    fn watch(&mut self, tag: String, ctx: &egui::Context) {
        self.watch_with(tag, None, ctx);
    }

    fn watch_with(&mut self, tag: String, completing: Option<Vec<Sys>>, ctx: &egui::Context) {
        if let Some(old) = &mut self.watch {
            old.stop();
        }
        if let Some(root) = self.root.clone() {
            self.watch = Some(Watch::start(root, tag, completing, ctx));
        }
    }

    /// Systèmes décochés lors de la publication de la version actuelle.
    fn missing_systems(&self) -> Vec<Sys> {
        let Some(root) = &self.root else { return Vec::new() };
        let s = Systems::read(root);
        [(s.windows, Sys::Windows), (s.linux, Sys::Linux), (s.macos, Sys::MacOs)]
            .into_iter()
            .filter_map(|(on, sys)| (!on).then_some(sys))
            .collect()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(watch) = &mut self.watch {
            watch.poll(ctx);
        }
        if let Some(check) = self.versions_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.versions_rx = None;
            self.apply_versions(check);
        }
        let Some(rx) = &self.rx else { return };
        let mut done = false;
        while let Ok(message) = rx.try_recv() {
            done |= matches!(message, Message::Done);
            self.state = match message {
                Message::Step(step) => match self.state {
                    State::Running { started, .. } => State::Running { step, started },
                    _ => State::Running { step, started: Instant::now() },
                },
                Message::Done => State::Done,
                Message::Failed(step, error) => State::Failed { step, error },
            };
        }
        if done {
            self.watch(format!("v{}", self.version.trim()), ctx);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        let running = matches!(self.state, State::Running { .. });
        if ctx.input(|i| i.viewport().close_requested()) {
            if running {
                // Ne pas couper un envoi en cours (commit, tag, push).
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.problem = Some("Publication en cours : attendez la fin avant de fermer.".into());
            } else {
                // Fermeture immédiate : les lectures GitHub en arrière-plan ne doivent pas
                // retenir la fenêtre (Windows la signalait « ne répond pas »).
                std::process::exit(0);
            }
        }
        if running || self.versions_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        } else if self.watch.is_some() {
            ctx.request_repaint_after(Duration::from_secs(20));
        }
        egui::CentralPanel::default().show(ctx, |ui| egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.heading("Publier une nouvelle version de GravCraft");
            ui.add_space(6.0);

            let cargo = match &self.current {
                Ok(v) => *v,
                Err(e) => {
                    ui.colored_label(Color32::from_rgb(200, 60, 60), e);
                    return;
                }
            };
            // Les boutons de version et le suivi partent de la dernière version publiée.
            let current = self.published().unwrap_or(cargo);
            let checking = self.versions_rx.is_some();
            egui::Grid::new("form").num_columns(2).spacing([12.0, 10.0]).show(ui, |ui| {
                ui.label("Dernière publiée");
                ui.horizontal(|ui| {
                    match self.versions.as_ref().and_then(|v| v.published) {
                        Some(p) => ui.label(RichText::new(p.to_string()).strong()),
                        None => ui.weak("aucun tag"),
                    };
                    ui.weak(if checking { "(tags de ce PC ; lecture de GitHub…)" } else { "(dernier tag vX.Y.Z)" });
                });
                ui.end_row();

                ui.label("Dans le dossier");
                let history = self.root.as_ref()
                    .and_then(|r| std::fs::read_to_string(r.join(HISTORY_FILE)).ok())
                    .as_deref()
                    .and_then(history_head)
                    .map(|(h, _)| h.to_string())
                    .unwrap_or_else(|| "?".into());
                ui.weak(format!("Cargo.toml {cargo} · historique.txt {history}"));
                ui.end_row();

                ui.label("Nouvelle version");
                ui.add_enabled_ui(!running, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.version).desired_width(80.0));
                        for (text, v) in [
                            ("Correctif", current.patch()),
                            ("Évolution", current.minor()),
                            ("Majeure", current.major()),
                        ] {
                            if ui.button(format!("{text} {v}")).clicked() {
                                self.version = v.to_string();
                            }
                        }
                    });
                });
                ui.end_row();

                ui.label("Libellé");
                ui.add_enabled(
                    !running,
                    // Plusieurs lignes à l'écran pour un libellé long ; les retours
                    // à la ligne tapés sont remplacés par des espaces (voir `label`).
                    egui::TextEdit::multiline(&mut self.label)
                        .hint_text("Ce qui change dans cette version")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                ui.end_row();

                ui.label("Systèmes");
                ui.add_enabled_ui(!running, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.systems.windows, "Windows");
                        ui.checkbox(&mut self.systems.linux, "Linux");
                        ui.checkbox(&mut self.systems.macos, "macOS")
                            .on_hover_text("GitHub manque parfois de machines Mac : la construction peut alors rester bloquée.");
                    });
                });
                ui.end_row();
            });
            if let Some(check) = &self.versions {
                if check.warnings.is_empty() {
                    if !checking {
                        ui.colored_label(Color32::from_rgb(60, 150, 90), format!("✔ Versions cohérentes : {} est proposée.", check.proposed));
                    }
                } else {
                    for warning in &check.warnings {
                        ui.colored_label(Color32::from_rgb(210, 120, 20), format!("⚠ {warning}"));
                    }
                }
            }
            match self.changes {
                Some(0) => ui.weak("Aucune modification en attente : seul le numéro de version changera."),
                Some(n) => ui.weak(format!("{n} fichier(s) modifié(s) seront inclus dans cette version.")),
                None => ui.weak("État Git inconnu (Git est-il installé ?)."),
            };

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let ready = matches!(self.state, State::Ready | State::Failed { .. });
                if ui
                    .add_enabled(ready, egui::Button::new(RichText::new("  Publier  ").strong()))
                    .clicked()
                {
                    self.start(ctx);
                }
                if ui.add_enabled(!running, egui::Button::new("Actualiser")).clicked() {
                    self.state = State::Ready;
                    self.problem = None;
                    self.refresh();
                }
                if self.watch.is_none() && !running && ui.button(format!("Suivre la publication {current}")).clicked() {
                    self.watch(format!("v{current}"), ctx);
                }
            });
            if !running && self.watch.is_none() {
                ui.horizontal_wrapped(|ui| {
                    for system in self.missing_systems() {
                        if ui
                            .button(format!("Compléter la version {current} avec {}", system.name()))
                            .on_hover_text(format!(
                                "Construit {} seul sur GitHub, sans changer de version, et l'ajoute à la Release {current} déjà publiée.",
                                system.name()
                            ))
                            .clicked()
                        {
                            self.watch_with(format!("v{current}"), Some(vec![system]), ctx);
                        }
                    }
                });
            }
            if let Some(problem) = &self.problem {
                ui.colored_label(Color32::from_rgb(200, 60, 60), problem);
            }

            ui.separator();
            let (active, failed) = match &self.state {
                State::Ready => (None, None),
                State::Running { step, .. } => (Some(*step), None),
                State::Done => (Some(STEPS.len()), None),
                State::Failed { step, .. } => (None, Some(*step)),
            };
            for (i, name) in STEPS.iter().enumerate() {
                let (mark, color) = if failed == Some(i) {
                    ("✖", Color32::from_rgb(200, 60, 60))
                } else if failed.is_some_and(|f| i < f) || active.is_some_and(|a| i < a) {
                    ("✔", Color32::from_rgb(60, 150, 90))
                } else if active == Some(i) {
                    ("…", ui.visuals().strong_text_color())
                } else {
                    ("○", ui.visuals().weak_text_color())
                };
                ui.label(RichText::new(format!("{mark}  {name}")).color(color));
            }
            if let State::Running { started, .. } = &self.state {
                ui.weak(format!("En cours depuis {} s", started.elapsed().as_secs()));
            }
            match &self.state {
                State::Done => {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("GravCraft {} est envoyé. GitHub construit maintenant les installeurs {} (20 minutes environ).", self.version, self.systems.names().join(", "))).strong());
                }
                State::Failed { error, .. } => {
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut error.as_str())
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY),
                        );
                    });
                }
                _ => {}
            }
            if let Some(watch) = &mut self.watch {
                ui.separator();
                watch.ui(ui, ctx);
            }
        }));
    }
}

fn icon() -> egui::IconData {
    match image::load_from_memory(include_bytes!("../../../assets/gravcraft.png")) {
        Ok(image) => {
            let image = image.into_rgba8();
            let (width, height) = image.dimensions();
            egui::IconData { rgba: image.into_raw(), width, height }
        }
        Err(_) => egui::IconData::default(),
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Publier GravCraft")
            .with_inner_size([640.0, 720.0])
            .with_icon(icon()),
        ..Default::default()
    };
    eframe::run_native("Publier GravCraft", options, Box::new(|_| Ok(Box::new(App::new()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_and_increment() {
        let v = Version::parse("0.1.9").unwrap();
        assert_eq!(v.patch().to_string(), "0.1.10");
        assert_eq!(v.minor().to_string(), "0.2.0");
        assert_eq!(v.major().to_string(), "1.0.0");
        assert!(Version::parse("0.1.10").unwrap() > v);
        assert!(Version::parse("v1.2").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
    }

    #[test]
    fn only_the_package_version_changes_and_line_endings_stay() {
        let toml = "[package]\r\nname = \"gravcraft\"\r\nversion = \"0.1.1\"\r\n\r\n[dependencies]\r\nanyhow = { version = \"1.0\" }\r\n";
        let out = with_version(toml, Version(0, 1, 2)).unwrap();
        assert_eq!(out, toml.replace("0.1.1", "0.1.2"));
        assert!(out.contains("version = \"1.0\""));
    }

    #[test]
    fn systems_round_trip_and_tolerate_missing_values() {
        let s = Systems { windows: false, linux: true, macos: true };
        assert_eq!(Systems::parse(&s.to_json()), s);
        assert_eq!(Systems::parse("{\"macos\":true}"), Systems { windows: true, linux: true, macos: true });
        assert_eq!(Systems::parse(""), Systems::default());
        assert_eq!(s.names(), ["Linux", "macOS"]);
    }

    #[test]
    fn history_keeps_an_already_translated_line() {
        let text = "0.9.0\ten: Five languages\tfr: Cinq langues\n0.8.1\tAncien\n";
        let out = with_history_entry(text, Version(0, 9, 0), "Saisi à la publication");
        assert_eq!(out, text);
        let out = with_history_entry("0.8.1\tAncien\n", Version(0, 9, 0), "  Nouveau   libellé ");
        assert_eq!(out, "0.9.0\tNouveau libellé\n0.8.1\tAncien\n");
    }

    fn facts(cargo: &str, history: &str, local: Option<&str>, remote: Remote) -> VersionFacts {
        VersionFacts {
            cargo: Version::parse(cargo),
            history: history_head(history),
            local_tag: local.and_then(Version::parse),
            remote,
        }
    }
    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn a_prepared_version_is_proposed_as_is() {
        // Situation du 2026-12-11 : tag v0.17.1, Cargo.toml et historique.txt déjà en 0.18.0.
        let history = "0.18.0\ten: Simpler search\tfr: Recherche\n0.17.1\ten: Pages\n";
        let check = analyse(&facts("0.18.0", history, Some("0.17.1"), Remote::Found(Some(v("0.17.1")))));
        assert_eq!(check.published, Some(v("0.17.1")));
        assert_eq!(check.proposed, v("0.18.0"));
        assert_eq!(check.label.as_deref(), Some("Simpler search"));
        assert!(check.warnings.is_empty(), "{:?}", check.warnings);
    }

    #[test]
    fn after_a_publication_the_next_patch_is_proposed() {
        let check = analyse(&facts("0.17.1", "0.17.1\ten: Pages\n", Some("0.17.1"), Remote::Found(Some(v("0.17.1")))));
        assert_eq!(check.proposed, v("0.17.2"));
        assert_eq!(check.label, None);
        assert_eq!(check.warnings.len(), 1, "{:?}", check.warnings);
        assert!(check.warnings[0].contains("pas encore de ligne pour 0.17.2"));
    }

    #[test]
    fn inconsistencies_are_reported() {
        // GitHub en avance sur ce PC, Cargo.toml en retard.
        let check = analyse(&facts("0.16.0", "0.16.0\tx\n", Some("0.16.0"), Remote::Found(Some(v("0.17.1")))));
        assert_eq!(check.published, Some(v("0.17.1")));
        assert_eq!(check.proposed, v("0.17.2"));
        let all = check.warnings.join("\n");
        assert!(all.contains("GitHub a déjà v0.17.1") && all.contains("en retard") && all.contains("s'arrête à 0.16.0"), "{all}");
        // Tag local non envoyé.
        let check = analyse(&facts("0.18.0", "0.18.0\ten: a\n", Some("0.18.0"), Remote::Found(Some(v("0.17.1")))));
        assert_eq!(check.proposed, v("0.18.1"));
        assert!(check.warnings.iter().any(|w| w.contains("pas sur GitHub")), "{:?}", check.warnings);
        // Historique et Cargo.toml en désaccord, numéros sautés, GitHub injoignable.
        let check = analyse(&facts("0.20.0", "0.18.0\ten: a\n", Some("0.17.1"), Remote::Unreachable("fatal: 403\n".into())));
        assert_eq!(check.proposed, v("0.20.0"));
        let all = check.warnings.join("\n");
        assert!(all.contains("injoignable") && all.contains("fatal: 403") && all.contains("sautés") && all.contains("mettez-les d'accord"), "{all}");
        // Pendant la lecture de GitHub : rien à signaler de ce côté.
        let check = analyse(&facts("0.18.0", "0.18.0\ten: a\n", Some("0.17.1"), Remote::Pending));
        assert!(check.warnings.is_empty(), "{:?}", check.warnings);
    }

    #[test]
    fn tags_are_read_from_git_output() {
        let out = "abc\trefs/tags/v0.9.0\ndef\trefs/tags/v0.17.1\n0\trefs/tags/v0.10.2\n1\trefs/tags/essai\n";
        assert_eq!(highest_tag(out.lines().filter_map(|l| l.split('\t').nth(1))), Some(v("0.17.1")));
        assert_eq!(highest_tag("v0.2.0\nv0.10.0\n".lines()), Some(v("0.10.0")));
        assert_eq!(highest_tag("".lines()), None);
    }

    #[test]
    fn changelog_is_in_english_with_links_and_dates() {
        let history = "0.9.0\ten: Five languages\tfr: Cinq langues\n0.8.1\tAncien\n\n";
        let dates = HashMap::from([("0.9.0".to_string(), "2026-12-06".to_string())]);
        let out = changelog(history, &dates);
        assert!(out.starts_with("# Changelog\n"));
        assert!(out.contains("\n## [0.9.0](https://github.com/erwanyves/gravcraft/releases/tag/v0.9.0) \u{2013} 2026-12-06\n\nFive languages\n"), "{out}");
        assert!(out.contains("\n## [0.8.1](https://github.com/erwanyves/gravcraft/releases/tag/v0.8.1)\n\nAncien\n"), "{out}");
        assert!(!out.contains("Cinq"));
        assert_eq!(today().len(), 10);
    }
}

#[cfg(test)]
mod publish_tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        assert!(Command::new("git").current_dir(dir).args(args).status().unwrap().success(), "git {args:?}");
    }

    #[test]
    #[ignore = "crée un dépôt et compile un petit projet : cargo test -- --ignored"]
    fn full_publication_on_a_scratch_repository() {
        let base = std::env::temp_dir().join(format!("publier-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, remote) = (base.join("gravcraft"), base.join("remote.git"));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("workflows-a-deplacer")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\r\nname = \"gravcraft\"\r\nversion = \"0.1.1\"\r\nedition = \"2021\"\r\n\r\n[workspace]\r\n").unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n#[test] fn ok() {}\n").unwrap();
        std::fs::write(root.join(".gitignore"), "/target/\npublier.log\n").unwrap();
        git(&base, &["init", "-q", "--bare", "remote.git"]);
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"]);
        git(&root, &["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&root, &["config", "user.name", "t"]);
        git(&root, &["config", "user.email", "t@t"]);
        std::fs::write(root.join("workflows-a-deplacer/release.yml"), "name: x\n").unwrap();

        let (tx, rx) = channel();
        let systems = Systems { windows: true, linux: false, macos: true };
        publish(root.clone(), Version(0, 1, 2), "Essai".into(), systems, tx, egui::Context::default());
        let messages: Vec<String> = rx.try_iter().map(|m| match m {
            Message::Step(s) => format!("step{s}"),
            Message::Done => "done".into(),
            Message::Failed(s, e) => format!("failed{s}: {e}"),
        }).collect();
        assert_eq!(messages, ["step0", "step1", "step2", "step3", "done"], "{messages:?}");
        let toml = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        assert!(toml.contains("version = \"0.1.2\"\r\n"));
        assert!(root.join(".github/workflows/release.yml").is_file());
        assert_eq!(Systems::read(&root), systems);
        assert!(!root.join("workflows-a-deplacer/release.yml").exists());
        let tags = run(&remote, "git", &["tag", "-l", "-n1"]).unwrap();
        assert!(tags.contains("v0.1.2") && tags.contains("Essai"), "{tags}");
        let log = run(&remote, "git", &["log", "--oneline", "main"]).unwrap();
        assert!(log.contains("GravCraft 0.1.2"), "{log}");
        assert!(tag_exists(&root, "v0.1.2"));
        let shown = run(&remote, "git", &["show", "main:CHANGELOG.md"]).unwrap();
        assert!(shown.contains("## [0.1.2]") && shown.contains("Essai"), "{shown}");

        // Relance sans macOS : publication.json, nouveau commit, tag déplacé avec ses notes.
        let before = run(&remote, "git", &["rev-parse", "v0.1.2^{commit}"]).unwrap();
        republish(&root, "v0.1.2", Sys::MacOs).unwrap();
        assert_eq!(Systems::read(&root), Systems { windows: true, linux: false, macos: false });
        let after = run(&remote, "git", &["rev-parse", "v0.1.2^{commit}"]).unwrap();
        assert_ne!(before, after);
        assert_eq!(after, run(&remote, "git", &["rev-parse", "main"]).unwrap());
        let tags = run(&remote, "git", &["tag", "-l", "-n1"]).unwrap();
        assert!(tags.contains("Essai"), "{tags}");
        let shown = run(&remote, "git", &["show", "--stat", "--format=%s", "main"]).unwrap();
        assert!(shown.contains("sans macOS") && shown.contains("publication.json"), "{shown}");
        // Plus rien à retirer : refus, rien ne change.
        assert!(republish(&root, "v0.1.2", Sys::Windows).is_err());

        // Tests en échec : rien n'est publié et Cargo.toml revient à l'identique.
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n#[test] fn ko() { panic!() }\n").unwrap();
        let before = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
        let (tx, rx) = channel();
        publish(root.clone(), Version(0, 1, 3), "Rate".into(), Systems::default(), tx, egui::Context::default());
        assert!(rx.try_iter().any(|m| matches!(m, Message::Failed(1, _))));
        assert_eq!(std::fs::read_to_string(root.join("Cargo.toml")).unwrap(), before);
        assert!(!tag_exists(&root, "v0.1.3"));
        let _ = std::fs::remove_dir_all(&base);
    }
}

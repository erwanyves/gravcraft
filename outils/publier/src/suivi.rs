//! Suivi de la construction sur GitHub Actions : état de chaque système, détection
//! d'un système bloqué ou en échec, annulation d'une construction.
//!
//! Lecture : API publique de GitHub (le dépôt est public). Annulation : jeton de
//! l'identifiant GitHub déjà enregistré dans Git sur ce PC (`git credential fill`).

use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const DEFAULT_REPO: &str = "erwanyves/gravcraft";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Sys {
    Windows,
    Linux,
    MacOs,
}

impl Sys {
    pub const ALL: [Sys; 3] = [Sys::Windows, Sys::Linux, Sys::MacOs];

    /// Nom attendu par le workflow (entrée « systemes »).
    pub fn key(self) -> &'static str {
        match self {
            Sys::Windows => "windows",
            Sys::Linux => "linux",
            Sys::MacOs => "macos",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sys::Windows => "Windows",
            Sys::Linux => "Linux",
            Sys::MacOs => "macOS",
        }
    }

    /// Système d'un job de construction, d'après son nom GitHub
    /// (« installeurs (macos-latest, dmg,app) »).
    pub fn of_job(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        if !name.starts_with("installeurs") {
            return None;
        }
        if name.contains("windows") {
            Some(Sys::Windows)
        } else if name.contains("macos") {
            Some(Sys::MacOs)
        } else if name.contains("ubuntu") || name.contains("linux") {
            Some(Sys::Linux)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobState {
    Queued,
    Running,
    Success,
    Failed,
    Cancelled,
    Skipped,
}

impl JobState {
    fn of(status: &str, conclusion: Option<&str>) -> Self {
        match (status, conclusion) {
            ("completed", Some("success")) => JobState::Success,
            ("completed", Some("cancelled")) => JobState::Cancelled,
            ("completed", Some("skipped")) => JobState::Skipped,
            ("completed", _) => JobState::Failed,
            ("in_progress", _) => JobState::Running,
            _ => JobState::Queued,
        }
    }

    pub fn finished(self) -> bool {
        matches!(self, JobState::Success | JobState::Failed | JobState::Cancelled | JobState::Skipped)
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub name: String,
    pub system: Option<Sys>,
    pub state: JobState,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub id: u64,
    pub url: String,
    pub state: JobState,
    pub jobs: Vec<Job>,
}

impl Run {
    pub fn job(&self, system: Sys) -> Option<&Job> {
        self.jobs.iter().find(|j| j.system == Some(system))
    }

    /// Job final « publier » (création de la Release).
    pub fn release_job(&self) -> Option<&Job> {
        self.jobs.iter().find(|j| j.name == "publier")
    }
}

fn parse_jobs(value: &Value) -> Vec<Job> {
    value["jobs"]
        .as_array()
        .map(|jobs| {
            jobs.iter()
                .map(|j| {
                    let name = j["name"].as_str().unwrap_or_default().to_string();
                    Job {
                        system: Sys::of_job(&name),
                        state: JobState::of(j["status"].as_str().unwrap_or_default(), j["conclusion"].as_str()),
                        name,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Construction la plus récente du workflow de publication pour ce tag (toutes si `None`),
/// sauf celles de `skip`.
fn pick_run(value: &Value, tag: Option<&str>, skip: &[u64]) -> Option<(u64, String, JobState)> {
    value["workflow_runs"]
        .as_array()?
        .iter()
        .filter(|r| tag.is_none() || r["head_branch"].as_str() == tag)
        .filter_map(|r| Some((r["id"].as_u64()?, r)))
        .filter(|(id, _)| !skip.contains(id))
        .max_by_key(|(id, _)| *id)
        .map(|(id, r)| {
            (
                id,
                r["html_url"].as_str().unwrap_or_default().to_string(),
                JobState::of(r["status"].as_str().unwrap_or_default(), r["conclusion"].as_str()),
            )
        })
}

/// « owner/depot » d'après l'URL du remote origin.
fn repo_from_url(url: &str) -> Option<String> {
    let rest = url.trim().split("github.com").nth(1)?;
    let rest = rest.trim_start_matches([':', '/']).trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !repo.is_empty()).then(|| format!("{owner}/{repo}"))
}

fn git(root: &Path) -> Command {
    let mut command = Command::new("git");
    command.current_dir(root).env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

/// Jeton GitHub déjà enregistré dans Git (gestionnaire d'identifiants de Windows).
fn stored_token(root: &Path) -> Option<String> {
    use std::io::Write;
    let mut child = git(root)
        .args(["credential", "fill"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(b"protocol=https\nhost=github.com\n\n").ok()?;
    let output = child.wait_with_output().ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("password="))
        .map(str::to_string)
        .filter(|t| !t.is_empty())
}

pub struct GitHub {
    pub repo: String,
    token: Option<String>,
    agent: ureq::Agent,
}

impl GitHub {
    pub fn connect(root: &Path) -> Self {
        let repo = git(root)
            .args(["remote", "get-url", "origin"])
            .output()
            .ok()
            .and_then(|o| repo_from_url(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_else(|| DEFAULT_REPO.to_string());
        // Pas de connexion gardée ouverte entre deux lectures : espacées de 15 à 90 s, elles
        // tombaient sur une connexion coupée en silence (erreur 10060 sous Windows).
        let agent = ureq::AgentBuilder::new()
            .max_idle_connections(0)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build();
        GitHub { repo, token: stored_token(root), agent }
    }

    pub fn can_cancel(&self) -> bool {
        self.token.is_some()
    }

    /// Intervalle entre deux lectures : sans jeton, GitHub limite à 60 requêtes par heure.
    pub fn poll_interval(&self) -> Duration {
        Duration::from_secs(if self.token.is_some() { 15 } else { 90 })
    }

    pub fn actions_url(&self) -> String {
        format!("https://github.com/{}/actions", self.repo)
    }

    pub fn release_url(&self, tag: &str) -> String {
        format!("https://github.com/{}/releases/tag/{tag}", self.repo)
    }

    fn request(&self, method: &str, path: &str) -> ureq::Request {
        let mut request = self
            .agent
            .request(method, &format!("https://api.github.com/repos/{}/{path}", self.repo))
            .set("User-Agent", "publier-gravcraft")
            .set("Accept", "application/vnd.github+json");
        if let Some(token) = &self.token {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        request
    }

    /// Lecture, avec un second essai immédiat si le réseau a flanché.
    fn get(&self, path: &str) -> Result<Value, String> {
        let response = match self.request("GET", path).call() {
            Err(ureq::Error::Transport(_)) => self.request("GET", path).call(),
            other => other,
        };
        response
            .map_err(describe)?
            .into_json()
            .map_err(|e| format!("Réponse illisible de GitHub : {e}"))
    }

    /// Construction de publication la plus récente pour `tag` (hors `skip`), avec ses jobs.
    pub fn latest_run(&self, tag: Option<&str>, skip: &[u64]) -> Result<Option<Run>, String> {
        // Envois de tag et lancements manuels (complément d'une version).
        let runs = self.get("actions/workflows/release.yml/runs?per_page=20")?;
        let Some((id, url, state)) = pick_run(&runs, tag, skip) else {
            return Ok(None);
        };
        let jobs = parse_jobs(&self.get(&format!("actions/runs/{id}/jobs?per_page=50"))?);
        Ok(Some(Run { id, url, state, jobs }))
    }

    /// Identifiants des constructions de publication déjà connues.
    pub fn run_ids(&self) -> Result<Vec<u64>, String> {
        let runs = self.get("actions/workflows/release.yml/runs?per_page=50")?;
        Ok(runs["workflow_runs"]
            .as_array()
            .map(|a| a.iter().filter_map(|r| r["id"].as_u64()).collect())
            .unwrap_or_default())
    }

    /// Lance la construction de `systems` seuls pour `tag`, ajoutée à la Release existante.
    /// Le workflow est pris sur main (le tag peut porter une version plus ancienne du workflow).
    pub fn dispatch_completion(&self, tag: &str, systems: &[Sys]) -> Result<(), String> {
        if self.token.is_none() {
            return Err("Aucun identifiant GitHub enregistré sur ce PC.".into());
        }
        let keys: Vec<&str> = systems.iter().map(|s| s.key()).collect();
        let body = serde_json::json!({
            "ref": "main",
            "inputs": { "tag": tag, "systemes": keys.join(","), "completer": "true" }
        });
        self.request("POST", "actions/workflows/release.yml/dispatches")
            .send_json(body)
            .map(|_| ())
            .map_err(|e| match e {
                ureq::Error::Status(403 | 404, _) => {
                    "GitHub refuse le lancement : l'identifiant enregistré n'a peut-être pas le droit « workflow ».".into()
                }
                ureq::Error::Status(422, _) => {
                    "GitHub refuse le lancement : la branche main sur GitHub a-t-elle le workflow à jour (git push) ?".into()
                }
                e => describe(e),
            })
    }

    pub fn cancel(&self, run_id: u64) -> Result<(), String> {
        if self.token.is_none() {
            return Err("Aucun identifiant GitHub enregistré sur ce PC : annulez depuis la page Actions.".into());
        }
        match self.request("POST", &format!("actions/runs/{run_id}/cancel")).call() {
            Ok(_) => Ok(()),
            // 409 : construction déjà terminée, rien à annuler.
            Err(ureq::Error::Status(409, _)) => Ok(()),
            Err(e) => Err(describe(e)),
        }
    }
}

fn describe(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(403 | 429, _) => "GitHub limite le nombre de lectures : nouvel essai dans un moment.".into(),
        ureq::Error::Status(404, _) => "Dépôt ou construction introuvable sur GitHub.".into(),
        ureq::Error::Status(code, _) => format!("GitHub a répondu {code}."),
        ureq::Error::Transport(t) => {
            let detail = t.message().map(str::to_string).unwrap_or_else(|| t.kind().to_string());
            format!("GitHub ne répond pas ({detail}).")
        }
    }
}

/// Système à signaler : en échec, ou en attente de machine depuis plus de `limit`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Problem {
    Failed(Sys),
    Stuck(Sys),
}

impl Problem {
    pub fn system(self) -> Sys {
        match self {
            Problem::Failed(s) | Problem::Stuck(s) => s,
        }
    }
}

pub fn problem(run: &Run, queued_for: impl Fn(Sys) -> Duration, limit: Duration) -> Option<Problem> {
    let failed = run.jobs.iter().find_map(|j| match (j.system, j.state) {
        (Some(s), JobState::Failed | JobState::Cancelled) => Some(Problem::Failed(s)),
        _ => None,
    });
    failed.or_else(|| {
        Sys::ALL.into_iter().find_map(|s| {
            let job = run.job(s)?;
            (job.state == JobState::Queued && queued_for(s) >= limit).then_some(Problem::Stuck(s))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jobs_are_mapped_to_their_system() {
        assert_eq!(Sys::of_job("installeurs (windows-latest, nsis)"), Some(Sys::Windows));
        assert_eq!(Sys::of_job("installeurs (macos-latest, dmg,app)"), Some(Sys::MacOs));
        assert_eq!(Sys::of_job("installeurs (ubuntu-22.04, deb,appimage)"), Some(Sys::Linux));
        assert_eq!(Sys::of_job("publier"), None);
        assert_eq!(Sys::of_job("choix"), None);
    }

    #[test]
    fn repository_is_read_from_the_remote() {
        assert_eq!(repo_from_url("https://github.com/erwanyves/gravcraft.git\n").as_deref(), Some("erwanyves/gravcraft"));
        assert_eq!(repo_from_url("git@github.com:erwanyves/gravcraft.git").as_deref(), Some("erwanyves/gravcraft"));
        assert_eq!(repo_from_url("https://example.com/x"), None);
    }

    #[test]
    fn newest_run_of_the_tag_is_picked_and_skipped_runs_ignored() {
        let runs = json!({"workflow_runs": [
            {"id": 5, "head_branch": "v0.4.2", "status": "completed", "conclusion": "failure", "html_url": "a"},
            {"id": 9, "head_branch": "v0.4.2", "status": "queued", "conclusion": null, "html_url": "b"},
            {"id": 12, "head_branch": "v0.4.1", "status": "completed", "conclusion": "success", "html_url": "c"}
        ]});
        assert_eq!(pick_run(&runs, Some("v0.4.2"), &[]), Some((9, "b".into(), JobState::Queued)));
        assert_eq!(pick_run(&runs, Some("v0.4.2"), &[9]), Some((5, "a".into(), JobState::Failed)));
        assert_eq!(pick_run(&runs, Some("v0.5.0"), &[]), None);
        // Complément lancé sur main : toute construction plus récente que celles connues.
        assert_eq!(pick_run(&runs, None, &[5, 9, 12]), None);
        assert_eq!(pick_run(&runs, None, &[5, 9]), Some((12, "c".into(), JobState::Success)));
    }

    #[test]
    fn a_failed_or_long_queued_system_is_reported() {
        let jobs = parse_jobs(&json!({"jobs": [
            {"name": "choix", "status": "completed", "conclusion": "success"},
            {"name": "installeurs (windows-latest, nsis)", "status": "completed", "conclusion": "success"},
            {"name": "installeurs (ubuntu-22.04, deb,appimage)", "status": "in_progress", "conclusion": null},
            {"name": "installeurs (macos-latest, dmg,app)", "status": "queued", "conclusion": null},
            {"name": "publier", "status": "queued", "conclusion": null}
        ]}));
        let mut run = Run { id: 1, url: String::new(), state: JobState::Running, jobs };
        let limit = Duration::from_secs(600);
        assert_eq!(problem(&run, |_| Duration::from_secs(60), limit), None);
        assert_eq!(problem(&run, |_| Duration::from_secs(700), limit), Some(Problem::Stuck(Sys::MacOs)));
        run.jobs[2].state = JobState::Failed;
        assert_eq!(problem(&run, |_| Duration::ZERO, limit), Some(Problem::Failed(Sys::Linux)));
        assert_eq!(run.release_job().map(|j| j.state), Some(JobState::Queued));
    }
}

//! Mises à jour, comme dans Papier : au démarrage, GravCraft lit `latest.json`
//! dans la dernière Release GitHub. Un installeur dont la signature ne
//! correspond pas à la clé publique intégrée est refusé.
//!
//! La clé (assets/gravcraft.key.pub) est créée par premiere-publication.bat.
//! Tant qu'elle n'existe pas, build.rs désactive la recherche.

use cargo_packager_updater::{semver::Version, Config, Error, Update, UpdaterBuilder, WindowsConfig, WindowsUpdateInstallMode};
use std::time::Duration;

pub const PAGE: &str = "https://github.com/erwanyves/gravcraft/releases/latest";
const ENDPOINT: &str = "https://github.com/erwanyves/gravcraft/releases/latest/download/latest.json";
#[cfg(cle_publique)]
const CLE: Option<&str> = Some(include_str!("../assets/gravcraft.key.pub"));
#[cfg(not(cle_publique))]
const CLE: Option<&str> = None;

pub fn possible() -> bool {
    CLE.is_some()
}

#[derive(Clone)]
pub struct Disponible {
    pub version: String,
    maj: Update,
}

impl Disponible {
    /// Faux pour un paquet .deb ou une compilation lancée depuis `target`.
    pub fn installable(&self) -> bool {
        let depuis_target = std::env::current_exe()
            .map(|exe| exe.components().any(|p| p.as_os_str() == "target"))
            .unwrap_or(true);
        !depuis_target
            && if cfg!(target_os = "linux") {
                std::env::var_os("APPIMAGE").is_some()
            } else {
                cfg!(any(windows, target_os = "macos"))
            }
    }

    /// Télécharge, vérifie la signature, installe. Sous Windows, l'installeur
    /// prend la main et GravCraft se ferme.
    pub fn installer(&self) -> Result<(), String> {
        self.maj.download_and_install().map_err(|e| e.to_string())
    }
}

/// `Ok(None)` : à jour, ou recherche désactivée.
pub fn chercher() -> Result<Option<Disponible>, String> {
    let Some(cle) = CLE else { return Ok(None) };
    let config = Config {
        endpoints: vec![ENDPOINT.parse().map_err(|e| format!("{e}"))?],
        pubkey: cle.trim().to_string(),
        windows: Some(WindowsConfig {
            installer_args: None,
            install_mode: Some(WindowsUpdateInstallMode::Passive),
        }),
    };
    let actuelle = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())?;
    let maj = match UpdaterBuilder::new(actuelle, config).timeout(Duration::from_secs(20)).build().and_then(|u| u.check()) {
        // Version publiée sans installeur pour ce système : rien à proposer.
        Err(Error::TargetNotFound(_)) => None,
        r => r.map_err(|e| e.to_string())?,
    };
    Ok(maj.map(|maj| Disponible { version: maj.version.trim_start_matches('v').to_string(), maj }))
}

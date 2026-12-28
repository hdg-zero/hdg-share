//! Fenêtre : l'interface QML du dossier `ui`, affichée par Quickshell. Elle parle au service par sa socket.

use std::{
    env, io,
    os::unix::process::CommandExt as _,
    path::PathBuf,
    process::{Command, Stdio},
};

use anyhow::{Context as _, bail};

use crate::paths;

/// Dossier installé par le paquet ; `HDG_SHARE_UI` le remplace pendant le développement.
const INSTALLED: &str = "/usr/share/hdg-share/ui";

/// Ouvre la fenêtre, ou la ramène au premier plan. Avec `toggle`, ferme celle qui est ouverte.
pub(crate) fn open(toggle: bool) -> anyhow::Result<()> {
    let folder = env::var_os("HDG_SHARE_UI").map_or_else(|| INSTALLED.into(), PathBuf::from);
    if !folder.join("shell.qml").exists() {
        bail!("la fenêtre n'est pas installée dans {}", folder.display());
    }
    let quickshell = || {
        let mut command = Command::new("quickshell");
        command.arg("--path").arg(&folder);
        command
    };
    let missing = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => anyhow::anyhow!("quickshell est introuvable"),
        _ => error.into(),
    };
    let running = quickshell()
        .args(["ipc", "call", "window", if toggle { "toggle" } else { "show" }])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(missing)?;
    if running.success() {
        return Ok(());
    }
    let error = quickshell()
        .arg("--no-duplicate")
        .env("HDG_SHARE_PROGRAM", env::current_exe().context("programme introuvable")?)
        .env("HDG_SHARE_SOCKET", paths::socket()?)
        .exec();
    // Ne revient qu'en cas d'échec.
    Err(missing(error))
}

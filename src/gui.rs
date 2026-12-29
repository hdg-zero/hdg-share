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

/// Une ligne de commande ne peut pas transporter plus par argument.
const MAX_LIST: usize = 100 * 1024;

/// Ouvre la fenêtre, ou la ramène au premier plan, avec des fichiers à envoyer s'il y en a. Avec `toggle`, ferme
/// celle qui est ouverte.
pub(crate) fn open(toggle: bool, files: &[PathBuf]) -> anyhow::Result<()> {
    let folder = env::var_os("HDG_SHARE_UI").map_or_else(|| INSTALLED.into(), PathBuf::from);
    if !folder.join("shell.qml").exists() {
        bail!("la fenêtre n'est pas installée dans {}", folder.display());
    }
    // Un objet : quickshell découperait un argument qui commence par un crochet.
    let list = serde_json::json!({ "files": files }).to_string();
    if list.len() > MAX_LIST {
        bail!("trop de fichiers à la fois : choisissez plutôt leur dossier");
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
    let mut call = quickshell();
    call.args(["ipc", "call", "window"]);
    match (toggle, files) {
        (true, _) => call.arg("toggle"),
        (false, []) => call.arg("show"),
        (false, _) => call.args(["send", &list]),
    };
    let running = call.stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(missing)?;
    if running.success() {
        return Ok(());
    }
    let error = quickshell()
        .arg("--no-duplicate")
        .env("HDG_SHARE_PROGRAM", env::current_exe().context("programme introuvable")?)
        .env("HDG_SHARE_SOCKET", paths::socket()?)
        .env("HDG_SHARE_FILES", list)
        // Sans thème de plateforme, Qt dessine son propre sélecteur de fichiers. Celui-ci demande au portail du
        // bureau, qui ouvre celui que l'utilisateur a choisi.
        .env("QT_QPA_PLATFORMTHEME", "xdgdesktopportal")
        .exec();
    // Ne revient qu'en cas d'échec.
    Err(missing(error))
}

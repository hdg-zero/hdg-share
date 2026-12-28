//! Ouverture d'un fichier, d'un dossier ou d'un lien reçu, toujours à la demande de l'utilisateur.
//!
//! Le service ne lance aucun processus : systemd ouvre les fichiers dans une unité à part, qui n'hérite pas
//! de ses restrictions et lui survit, et le portail du bureau ouvre les liens.

use std::{collections::HashMap, path::Path};

use anyhow::Context as _;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant};

use crate::text::Link;

/// Extensions qui lancent un programme : aucun bouton ne propose de les ouvrir.
const PROGRAMS: [&str; 22] = [
    "appimage", "bash", "bat", "bin", "cmd", "com", "csh", "desktop", "exe", "fish", "jar", "js", "lnk",
    "msi", "pl", "ps1", "py", "run", "scr", "sh", "vbs", "zsh",
];

/// Peut-on proposer d'ouvrir ce fichier d'un clic ?
pub(super) fn is_safe(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    !PROGRAMS.contains(&extension.to_ascii_lowercase().as_str())
}

pub(super) async fn file(session: &Connection, path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(path.exists(), "ce fichier n'est plus là : {}", path.display());
    launch(session, path).await
}

/// Montre un fichier dans son dossier.
pub(super) async fn in_folder(session: &Connection, path: &Path) -> anyhow::Result<()> {
    const MANAGER: &str = "org.freedesktop.FileManager1";
    let folder = path.parent().unwrap_or(path);
    anyhow::ensure!(folder.exists(), "ce dossier n'est plus là : {}", folder.display());
    if let (true, Ok(url)) = (path.exists(), url::Url::from_file_path(path)) {
        let items = (vec![url.as_str()], "");
        let path = "/org/freedesktop/FileManager1";
        if session.call_method(Some(MANAGER), path, Some(MANAGER), "ShowItems", &items).await.is_ok() {
            return Ok(());
        }
    }
    launch(session, folder).await
}

pub(super) async fn folder(session: &Connection, path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(path.exists(), "ce dossier n'existe pas encore : {}", path.display());
    launch(session, path).await
}

/// `xdg-open`, dans une unité éphémère.
async fn launch(session: &Connection, path: &Path) -> anyhow::Result<()> {
    const SYSTEMD: &str = "org.freedesktop.systemd1";
    let path = path.to_str().context("chemin illisible")?;
    let command = vec![("/usr/bin/xdg-open", vec!["xdg-open", path], false)];
    let properties: Vec<(&str, Variant<'_>)> = vec![
        ("Description", "Ouverture d'un fichier reçu par hdg-share".into()),
        ("ExecStart", command.into()),
        ("Slice", "app.slice".into()),
        // `xdg-open` se termine dès l'application lancée : elle doit lui survivre.
        ("KillMode", "process".into()),
        ("CollectMode", "inactive-or-failed".into()),
    ];
    let name = format!("app-hdg-share-{}.service", super::random_id());
    let auxiliary: Vec<(&str, Vec<(&str, OwnedVariant)>)> = Vec::new();
    session
        .call_method(
            Some(SYSTEMD),
            "/org/freedesktop/systemd1",
            Some("org.freedesktop.systemd1.Manager"),
            "StartTransientUnit",
            &(name, "fail", properties, auxiliary),
        )
        .await
        .context("systemd n'a pas pu ouvrir le fichier")?;
    Ok(())
}

pub(super) async fn link(session: &Connection, link: &Link) -> anyhow::Result<()> {
    let options: HashMap<&str, Variant<'_>> = HashMap::new();
    let reply = session
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.OpenURI"),
            "OpenURI",
            &("", &link.url, options),
        )
        .await
        .context("le portail du bureau est absent ; le lien est dans le presse-papiers")?;
    reply.body().deserialize::<OwnedObjectPath>().map(drop).context("réponse inattendue du portail")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_not_offered() {
        for name in ["a.sh", "a.Desktop", "a.AppImage", "a.pdf.exe"] {
            assert!(!is_safe(Path::new(name)), "{name}");
        }
        for name in ["a.jpg", "sh", "a", "a.pdf"] {
            assert!(is_safe(Path::new(name)), "{name}");
        }
    }
}

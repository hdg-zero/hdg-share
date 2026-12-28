//! Presse-papiers Wayland, par le protocole `ext-data-control` : ni fenêtre, ni commande externe dont les
//! arguments ou l'entrée pourraient être observés. Le texte reste en mémoire jusqu'à la copie suivante.

use std::time::Duration;

use anyhow::Context as _;
use tokio::time::timeout;
use wl_clipboard_rs::copy::{MimeType, Options, Source};

/// Un compositeur bloqué ne doit pas faire attendre le téléphone.
const PATIENCE: Duration = Duration::from_secs(5);

pub(super) async fn copy(text: String) -> anyhow::Result<()> {
    let copy = tokio::task::spawn_blocking(move || {
        Options::new().copy(Source::Bytes(text.into_bytes().into_boxed_slice()), MimeType::Text)
    });
    timeout(PATIENCE, copy)
        .await
        .context("le presse-papiers ne répond pas")??
        .context("presse-papiers indisponible")
}

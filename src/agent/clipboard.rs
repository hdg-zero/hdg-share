//! Presse-papiers Wayland, par le protocole `ext-data-control` : ni fenêtre, ni commande externe dont les
//! arguments ou l'entrée pourraient être observés. Le texte reste en mémoire jusqu'à la copie suivante.

use std::{io::Read as _, time::Duration};

use anyhow::{Context as _, bail};
use tokio::time::timeout;
use wl_clipboard_rs::{
    copy::{MimeType, Options, Source},
    paste,
};

use super::parcel::MAX_TEXT;

/// Un compositeur bloqué, ou le programme qui tient le presse-papiers, ne doit faire attendre personne.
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

/// Texte du presse-papiers.
pub(super) async fn read() -> anyhow::Result<String> {
    let read = tokio::task::spawn_blocking(|| {
        let (seat, kind) = (paste::Seat::Unspecified, paste::MimeType::Text);
        let (pipe, _) = match paste::get_contents(paste::ClipboardType::Regular, seat, kind) {
            Ok(content) => content,
            Err(paste::Error::NoSeats | paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => {
                bail!("le presse-papiers ne contient pas de texte")
            }
            Err(error) => return Err(error).context("presse-papiers indisponible"),
        };
        let mut content = Vec::new();
        // Un octet de plus que la limite, pour savoir qu'elle est dépassée.
        pipe.take(MAX_TEXT as u64 + 1).read_to_end(&mut content)?;
        String::from_utf8(content).context("le presse-papiers ne contient pas de texte lisible")
    });
    timeout(PATIENCE, read).await.context("le presse-papiers ne répond pas")??
}

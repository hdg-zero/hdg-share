//! Ce que ce poste envoie : des fichiers, des dossiers ou un texte.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, bail, ensure};
use hyper::body::Bytes;
use jiff::Timestamp;
use tokio::{
    sync::mpsc,
    task::{JoinHandle, spawn_blocking},
};

use crate::{
    protocol::dto::{self, Device, Metadata, Offer},
    text::{self, count},
};

/// Au-delà, LocalSend traite un texte comme un fichier.
const MAX_MESSAGE: usize = 16 * 1024;
pub(super) const MAX_TEXT: usize = 1 << 20;
/// La description d'un envoi tient en un message, que le téléphone garde en mémoire.
const MAX_FILES: usize = 10_000;
/// Au plus quatre morceaux d'un fichier sont en mémoire à la fois.
const CHUNK: usize = 256 * 1024;

pub(super) struct Item {
    /// Nom, précédé des dossiers envoyés avec lui.
    pub(super) name: String,
    pub(super) size: u64,
    modified: Option<Timestamp>,
    source: Source,
}

enum Source {
    File(PathBuf),
    Text(String),
}

pub(super) struct Parcel {
    pub(super) items: Vec<Item>,
    pub(super) size: u64,
}

impl Parcel {
    pub(super) fn text(text: String) -> anyhow::Result<Self> {
        ensure!(!text.trim().is_empty(), "le texte est vide");
        ensure!(text.len() <= MAX_TEXT, "ce texte est trop long : envoyez-le dans un fichier");
        let size = text.len() as u64;
        let item = Item { name: "texte.txt".to_owned(), size, modified: None, source: Source::Text(text) };
        Ok(Self { items: vec![item], size })
    }

    /// Parcourt les dossiers. Un disque lent ne bloque pas le service.
    pub(super) async fn files(paths: Vec<PathBuf>) -> anyhow::Result<Self> {
        spawn_blocking(move || {
            let mut items = Vec::new();
            for path in &paths {
                ensure!(path.is_absolute(), "{} : un chemin absolu est attendu", path.display());
                // « dossier/.. » n'a pas de nom à montrer au téléphone.
                let name = path.file_name().with_context(|| format!("{} n'a pas de nom", path.display()))?;
                // Un lien donné explicitement est suivi. Ceux d'un dossier ne le sont pas.
                let metadata = fs::metadata(path).with_context(|| path.display().to_string())?;
                add(&mut items, path, &name.to_string_lossy(), &metadata, true)?;
            }
            ensure!(!items.is_empty(), "aucun fichier à envoyer");
            let size = items.iter().fold(0_u64, |sum, item| sum.saturating_add(item.size));
            Ok(Self { items, size })
        })
        .await?
    }

    pub(super) fn is_text(&self) -> bool {
        matches!(self.items.as_slice(), [Item { source: Source::Text(_), .. }])
    }

    pub(super) fn summary(&self) -> String {
        match self.items.as_slice() {
            [Item { source: Source::Text(_), .. }] => "un texte".to_owned(),
            [item] => text::clean(&item.name, 80),
            items => count(items.len(), "fichier"),
        }
    }

    /// Les fichiers sont désignés par leur rang.
    pub(super) fn offer(&self, info: Device) -> Offer {
        let files: HashMap<String, dto::File> = self
            .items
            .iter()
            .enumerate()
            .map(|(rank, item)| {
                let id = rank.to_string();
                let preview = match &item.source {
                    Source::Text(text) if text.len() <= MAX_MESSAGE => Some(text.clone()),
                    _ => None,
                };
                let file = dto::File {
                    id: id.clone(),
                    file_name: item.name.clone(),
                    size: item.size,
                    file_type: kind(&item.name).to_owned(),
                    sha256: None,
                    preview,
                    metadata: item.modified.map(|date| Metadata { modified: Some(date.to_string()) }),
                };
                (id, file)
            })
            .collect();
        Offer { info, files }
    }
}

fn add(
    items: &mut Vec<Item>,
    path: &Path,
    name: &str,
    metadata: &fs::Metadata,
    asked: bool,
) -> anyhow::Result<()> {
    if metadata.is_dir() {
        let mut entries = fs::read_dir(path)
            .and_then(Iterator::collect::<io::Result<Vec<_>>>)
            .with_context(|| path.display().to_string())?;
        entries.sort_unstable_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let name = format!("{name}/{}", entry.file_name().to_string_lossy());
            let path = entry.path();
            let metadata = entry.metadata().with_context(|| path.display().to_string())?;
            add(items, &path, &name, &metadata, false)?;
        }
    } else if metadata.is_file() {
        ensure!(items.len() < MAX_FILES, "plus de {MAX_FILES} fichiers : envoyez-les dans une archive");
        items.push(Item {
            name: name.to_owned(),
            size: metadata.len(),
            modified: metadata.modified().ok().and_then(|date| Timestamp::try_from(date).ok()),
            source: Source::File(path.to_owned()),
        });
    } else if asked {
        bail!("{} n'est ni un fichier ni un dossier", path.display());
    }
    Ok(())
}

/// Lecture d'un fichier, faite au rythme où ses morceaux sont pris.
pub(super) struct Reading {
    pub(super) chunks: mpsc::Receiver<io::Result<Bytes>>,
    /// Dit, après un échec, si le fichier en est la cause.
    pub(super) end: JoinHandle<io::Result<()>>,
}

impl Item {
    pub(super) fn read(&self) -> Reading {
        let (sender, chunks) = mpsc::channel(2);
        let size = self.size;
        let end = match &self.source {
            Source::Text(text) => {
                let text = Bytes::copy_from_slice(text.as_bytes());
                spawn_blocking(move || {
                    let _ = sender.blocking_send(Ok(text));
                    Ok(())
                })
            }
            Source::File(path) => {
                let path = path.clone();
                spawn_blocking(move || {
                    let result = open(&path).and_then(|file| copy(file, size, &sender));
                    if let Err(error) = &result {
                        // Rompt la requête : le téléphone ne prend pas un début de fichier pour le fichier.
                        let _ = sender.blocking_send(Err(error.kind().into()));
                    }
                    result
                })
            }
        };
        Reading { chunks, end }
    }
}

fn open(path: &Path) -> io::Result<File> {
    // Un tube mis à la place du fichier ne bloquerait pas l'ouverture.
    let nonblock = rustix::fs::OFlags::NONBLOCK.bits().cast_signed();
    let file = OpenOptions::new().read(true).custom_flags(nonblock).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(io::ErrorKind::NotFound.into()) }
}

/// Lit exactement la taille annoncée. Un fichier qui grandit est envoyé tel qu'il était.
fn copy(mut file: File, size: u64, chunks: &mpsc::Sender<io::Result<Bytes>>) -> io::Result<()> {
    let mut left = size;
    while left > 0 {
        let mut chunk = vec![0; usize::try_from(left).map_or(CHUNK, |left| left.min(CHUNK))];
        file.read_exact(&mut chunk)?;
        left -= chunk.len() as u64;
        if chunks.blocking_send(Ok(chunk.into())).is_err() {
            break;
        }
    }
    Ok(())
}

/// Type d'un fichier. Le téléphone s'en sert pour ranger une image dans sa galerie.
fn kind(name: &str) -> &'static str {
    let extension = Path::new(name).extension().unwrap_or_default().to_string_lossy().to_lowercase();
    match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/x-wav",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "html" => "text/html",
        "json" => "application/json",
        "zip" => "application/zip",
        "epub" => "application/epub+zip",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[tokio::test]
    async fn a_folder_keeps_its_shape_and_its_links_are_not_followed() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("Vacances");
        fs::create_dir_all(root.join("jour 1")).unwrap();
        fs::write(root.join("jour 1/a.JPG"), "abc").unwrap();
        fs::write(root.join("b.txt"), "").unwrap();
        fs::write(folder.path().join("secret"), "secret").unwrap();
        symlink("../secret", root.join("lien")).unwrap();
        symlink("..", root.join("boucle")).unwrap();
        let parcel = Parcel::files(vec![root.clone()]).await.unwrap();
        let names: Vec<_> = parcel.items.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["Vacances/b.txt", "Vacances/jour 1/a.JPG"]);
        assert_eq!((parcel.size, parcel.summary()), (3, "2 fichiers".to_owned()));
        let offer = parcel.offer(Device::local("Bureau", "AB"));
        assert_eq!(offer.files["1"].file_type, "image/jpeg");
        assert!(offer.message().is_none() && offer.files["1"].metadata.is_some());
        // Un lien choisi par l'utilisateur l'est en connaissance de cause.
        assert_eq!(Parcel::files(vec![root.join("lien")]).await.unwrap().size, 6);
        assert!(Parcel::files(vec!["/dev/null".into()]).await.is_err());
        assert!(Parcel::files(vec![folder.path().join("absent")]).await.is_err());
        assert!(Parcel::files(vec!["relatif".into()]).await.is_err());
    }

    #[test]
    fn a_short_text_is_a_message() {
        let offer = |text: String| Parcel::text(text).unwrap().offer(Device::local("Bureau", "AB"));
        assert_eq!(offer("été".into()).message(), Some("été"));
        assert_eq!(offer("a".repeat(MAX_MESSAGE + 1)).message(), None);
        assert!(Parcel::text(" \n".into()).is_err());
        assert!(Parcel::text("a".repeat(MAX_TEXT + 1)).is_err());
    }

    #[tokio::test]
    async fn a_file_cut_short_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a");
        fs::write(&path, "abcdef").unwrap();
        let parcel = Parcel::files(vec![path.clone()]).await.unwrap();
        fs::write(&path, "abc").unwrap();
        let mut reading = parcel.items[0].read();
        assert!(reading.chunks.recv().await.unwrap().is_err());
        assert!(reading.end.await.unwrap().is_err());
        fs::write(&path, "abcdefghi").unwrap();
        let mut reading = parcel.items[0].read();
        assert_eq!(reading.chunks.recv().await.unwrap().unwrap(), "abcdef");
        assert!(reading.chunks.recv().await.is_none());
    }
}

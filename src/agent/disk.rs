//! Écriture des fichiers reçus.
//!
//! Un fichier est écrit sans nom (`O_TMPFILE`), puis nommé une fois complet : une coupure, un disque plein ou
//! un arrêt brutal n'en laisse rien, même sans nettoyage. Il est nommé par un appel qui échoue si le nom est
//! pris, donc rien n'est jamais écrasé. Tout part du descripteur du dossier de réception et ne suit aucun
//! lien symbolique.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Write as _},
    os::fd::{AsFd as _, AsRawFd as _, BorrowedFd, OwnedFd},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use aws_lc_rs::digest;
use icu_normalizer::ComposingNormalizerBorrowed;
use jiff::Timestamp;
use rustix::{
    fs::{
        AtFlags, CWD, FallocateFlags, Mode, OFlags, RenameFlags, Timespec, Timestamps, fallocate, fstatvfs,
        futimens, linkat, mkdirat, openat, renameat, renameat_with, unlinkat,
    },
    io::Errno,
};
use tokio::{sync::mpsc, task::JoinHandle};

use hyper::body::Bytes;

use crate::{protocol::identity::hex, text};

/// Écrire par grands blocs plutôt qu'à chaque enregistrement TLS.
const BUFFER: usize = 512 * 1024;
/// Morceaux en attente d'écriture : au-delà, le téléphone ralentit.
const QUEUE: usize = 8;
/// Longueur d'un nom, en octets. Le système en accepte 255 : le reste sert à numéroter un doublon.
const MAX_NAME: usize = 200;
const MAX_DEPTH: usize = 16;
const PARTIAL: &str = ".hdg-share-";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Full,
    Interrupted,
    /// Le contenu ne correspond pas à l'empreinte annoncée.
    Checksum,
    Other(String),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::Full,
            _ => Self::Other(error.to_string()),
        }
    }
}

impl From<Errno> for Failure {
    fn from(error: Errno) -> Self {
        io::Error::from(error).into()
    }
}

/// Chemin sûr d'un fichier dans le dossier de réception, d'après le nom envoyé. Seul `/` sépare des dossiers.
/// `None` s'il est trop profond.
pub(super) fn safe_path(name: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = name.split('/').filter(|part| !matches!(*part, "" | ".")).collect();
    if parts.len() > MAX_DEPTH {
        return None;
    }
    let mut path: Vec<String> = parts.into_iter().map(safe_name).collect();
    match path.first_mut() {
        // Un fichier caché dans Téléchargements passerait inaperçu.
        Some(first) if first.starts_with('.') => first.replace_range(..1, "_"),
        Some(_) => {}
        None => path.push("Sans nom".to_owned()),
    }
    Some(path)
}

fn safe_name(name: &str) -> String {
    let name = ComposingNormalizerBorrowed::new_nfc().normalize(name);
    let name: String =
        name.chars().filter(|&c| !text::hidden(c)).map(|c| if c == '\\' { '_' } else { c }).collect();
    let name = name.trim();
    match name {
        "" => "Sans nom".to_owned(),
        "." | ".." => "_".to_owned(),
        _ if name.len() <= MAX_NAME => name.to_owned(),
        _ => {
            let (stem, extension) = split(name);
            let extension = if extension.len() <= 20 { extension } else { "" };
            let mut end = (MAX_NAME - extension.len()).min(stem.len());
            while !stem.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{extension}", &stem[..end])
        }
    }
}

/// Sépare le nom de son extension, point compris. « .tar.gz » n'en fait qu'une.
fn split(name: &str) -> (&str, &str) {
    let dot = name.rfind('.').filter(|&dot| dot > 0).unwrap_or(name.len());
    let (stem, _) = name.split_at(dot);
    let dot = stem.strip_suffix(".tar").filter(|stem| !stem.is_empty()).map_or(dot, str::len);
    name.split_at(dot)
}

fn numbered(name: &str, number: u32) -> String {
    if number == 0 {
        return name.to_owned();
    }
    let (stem, extension) = split(name);
    format!("{stem} ({number}){extension}")
}

/// Essaie le nom, puis « nom (1) », « nom (2) »… jusqu'à en trouver un libre.
fn first_free<T>(
    name: &str,
    mut attempt: impl FnMut(&str) -> rustix::io::Result<T>,
) -> io::Result<(String, T)> {
    for number in 0..10_000 {
        let name = numbered(name, number);
        match attempt(&name) {
            Err(Errno::EXIST) => {}
            result => return Ok((name, result?)),
        }
    }
    Err(io::Error::other("trop de fichiers portent déjà ce nom"))
}

/// Dossier de réception, ouvert pour un envoi.
pub(super) struct Folder {
    path: PathBuf,
    root: OwnedFd,
    /// Dossiers déjà créés pour cet envoi : nom envoyé, nom obtenu.
    created: Mutex<HashMap<String, String>>,
}

const DIRECTORY: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(OFlags::CLOEXEC);

impl Folder {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        fs::create_dir_all(path)?;
        let root = openat(CWD, path, DIRECTORY, Mode::empty())?;
        Ok(Self { path: path.to_owned(), root, created: Mutex::default() })
    }

    /// Place disponible, en octets.
    pub(super) fn free(&self) -> io::Result<u64> {
        let space = fstatvfs(&self.root)?;
        Ok(space.f_bavail.saturating_mul(space.f_frsize))
    }

    /// Efface ce qu'un arrêt brutal a pu laisser, sur un système de fichiers sans `O_TMPFILE`.
    pub(super) fn clean(&self) {
        for entry in fs::read_dir(&self.path).into_iter().flatten().flatten() {
            if entry.file_name().to_str().is_some_and(|name| name.starts_with(PARTIAL)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Ouvre le sous-dossier `parts`, en le créant. Le premier niveau est toujours nouveau : un envoi ne se
    /// mélange pas à un dossier qui existait.
    fn enter(&self, parts: &[String]) -> io::Result<(PathBuf, Option<OwnedFd>)> {
        let Some((top, rest)) = parts.split_first() else { return Ok((self.path.clone(), None)) };
        let mode = Mode::from_raw_mode(0o755);
        let mut created = self.created.lock().unwrap_or_else(PoisonError::into_inner);
        let name = if let Some(name) = created.get(top) {
            name.clone()
        } else {
            let (name, ()) = first_free(top, |name| mkdirat(&self.root, name, mode))?;
            created.insert(top.clone(), name.clone());
            name
        };
        let flags = DIRECTORY | OFlags::NOFOLLOW;
        let mut path = self.path.join(&name);
        let mut folder = openat(&self.root, &name, flags, Mode::empty())?;
        for part in rest {
            match mkdirat(&folder, part, mode) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
            folder = openat(&folder, part, flags, Mode::empty())?;
            path.push(part);
        }
        Ok((path, Some(folder)))
    }
}

/// Fichier attendu.
pub(super) struct Expected {
    pub(super) path: Vec<String>,
    pub(super) size: u64,
    pub(super) sha256: Option<String>,
    pub(super) modified: Option<Timestamp>,
}

enum Piece {
    Data(Bytes),
    /// Tout est là. Sans ce signal, la fin des morceaux est une coupure.
    End,
}

/// Fichier en cours d'écriture, sur un fil à part : le disque ne bloque pas le service.
pub(super) struct Writer {
    pieces: mpsc::Sender<Piece>,
    task: JoinHandle<Result<PathBuf, Failure>>,
}

impl Writer {
    pub(super) fn start(folder: Arc<Folder>, expected: Expected) -> Self {
        let (pieces, receiver) = mpsc::channel(QUEUE);
        Self { pieces, task: tokio::task::spawn_blocking(move || write(&folder, &expected, receiver)) }
    }

    /// Transmet un morceau. `false` si l'écriture a échoué : `finish` dira pourquoi.
    pub(super) async fn push(&self, data: Bytes) -> bool {
        self.pieces.send(Piece::Data(data)).await.is_ok()
    }

    /// Termine le fichier et rend son emplacement.
    pub(super) async fn finish(self) -> Result<PathBuf, Failure> {
        let _ = self.pieces.send(Piece::End).await;
        drop(self.pieces);
        self.task.await.unwrap_or_else(|error| Err(Failure::Other(error.to_string())))
    }
}

fn write(
    folder: &Folder,
    expected: &Expected,
    mut pieces: mpsc::Receiver<Piece>,
) -> Result<PathBuf, Failure> {
    let unfinished = Unfinished::create(folder)?;
    if expected.size > 0 {
        // Réserve la place d'emblée : un disque trop petit se sait avant de recevoir des gigaoctets.
        let reserved = fallocate(&unfinished.file, FallocateFlags::KEEP_SIZE, 0, expected.size);
        if let Err(error @ (Errno::NOSPC | Errno::DQUOT | Errno::FBIG)) = reserved {
            return Err(error.into());
        }
    }
    let mut output = io::BufWriter::with_capacity(BUFFER, &unfinished.file);
    let mut hash = expected.sha256.as_ref().map(|_| digest::Context::new(&digest::SHA256));
    let mut size = 0;
    loop {
        match pieces.blocking_recv() {
            Some(Piece::Data(data)) => {
                size += data.len() as u64;
                if size > expected.size {
                    return Err(Failure::Other("le fichier est plus long qu'annoncé".to_owned()));
                }
                if let Some(hash) = &mut hash {
                    hash.update(&data);
                }
                output.write_all(&data)?;
            }
            Some(Piece::End) if size == expected.size => break,
            Some(Piece::End) | None => return Err(Failure::Interrupted),
        }
    }
    output.flush()?;
    drop(output);
    if let (Some(hash), Some(announced)) = (hash, &expected.sha256)
        && !announced.eq_ignore_ascii_case(&hex(hash.finish().as_ref()))
    {
        return Err(Failure::Checksum);
    }
    if let Some(date) =
        expected.modified.filter(|date| (Timestamp::UNIX_EPOCH..=Timestamp::now()).contains(date))
    {
        let time = Timespec { tv_sec: date.as_second(), tv_nsec: date.subsec_nanosecond().into() };
        let _ = futimens(&unfinished.file, &Timestamps { last_access: time, last_modification: time });
    }
    // Certains systèmes de fichiers n'annoncent un disque plein qu'ici.
    unfinished.file.sync_data()?;
    Ok(unfinished.name(folder, &expected.path)?)
}

struct Unfinished<'a> {
    file: File,
    /// Nom provisoire, sur un système de fichiers qui exige un nom.
    partial: Option<String>,
    root: BorrowedFd<'a>,
}

impl<'a> Unfinished<'a> {
    fn create(folder: &'a Folder) -> io::Result<Self> {
        let root = folder.root.as_fd();
        let mode = Mode::from_raw_mode(0o644);
        let flags = OFlags::WRONLY | OFlags::CLOEXEC;
        match openat(root, ".", flags | OFlags::TMPFILE, mode) {
            Ok(file) => Ok(Self { file: file.into(), partial: None, root }),
            // Selon le système de fichiers, la même absence a trois noms.
            Err(Errno::OPNOTSUPP | Errno::ISDIR | Errno::NOENT) => Self::create_named(folder),
            Err(error) => Err(error.into()),
        }
    }

    fn create_named(folder: &'a Folder) -> io::Result<Self> {
        let root = folder.root.as_fd();
        let name = format!("{PARTIAL}{}.part", super::random_id());
        let flags = OFlags::WRONLY | OFlags::CLOEXEC | OFlags::CREATE | OFlags::EXCL;
        let file = openat(root, &name, flags, Mode::from_raw_mode(0o644))?;
        Ok(Self { file: file.into(), partial: Some(name), root })
    }

    /// Donne au fichier son nom définitif.
    fn name(mut self, folder: &Folder, path: &[String]) -> io::Result<PathBuf> {
        let (name, parents) = path.split_last().ok_or_else(|| io::Error::other("nom vide"))?;
        let (parent, opened) = folder.enter(parents)?;
        let target = opened.as_ref().map_or(self.root, |folder| folder.as_fd());
        let (name, ()) = match &self.partial {
            None => {
                let link = format!("/proc/self/fd/{}", self.file.as_raw_fd());
                first_free(name, |name| linkat(CWD, &link, target, name, AtFlags::SYMLINK_FOLLOW))?
            }
            Some(partial) => first_free(name, |name| {
                match renameat_with(self.root, partial, target, name, RenameFlags::NOREPLACE) {
                    // Pas de renommage exclusif ici : le nom est d'abord réservé par un fichier vide.
                    Err(Errno::INVAL | Errno::NOSYS) => {
                        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
                        openat(target, name, flags, Mode::from_raw_mode(0o644))?;
                        renameat(self.root, partial, target, name).inspect_err(|_| {
                            let _ = unlinkat(target, name, AtFlags::empty());
                        })
                    }
                    result => result,
                }
            })?,
        };
        self.partial = None;
        Ok(parent.join(name))
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(name) = &self.partial {
            let _ = unlinkat(self.root, name, AtFlags::empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(name: &str) -> String {
        safe_path(name).unwrap().join("|")
    }

    #[test]
    fn a_name_cannot_leave_the_folder() {
        assert_eq!(names("../../etc/passwd"), "_|_|etc|passwd");
        assert_eq!(names("/etc/passwd"), "etc|passwd");
        assert_eq!(names("..\\..\\boot.ini"), "_._.._boot.ini");
        assert_eq!(names(".\u{200b}./x"), "_|x");
        assert_eq!(names(""), "Sans nom");
        assert_eq!(names("//./"), "Sans nom");
        assert_eq!(names(".bashrc"), "_bashrc");
        assert_eq!(names("photos/.nomedia"), "photos|.nomedia");
        assert_eq!(names("facture\u{202e}fdp.exe"), "facturefdp.exe");
        assert_eq!(names("e\u{301}te\u{301}\n.txt"), "été.txt");
        assert!(safe_path(&"a/".repeat(17)).is_none());
    }

    #[test]
    fn long_names_keep_their_extension() {
        let name = names(&format!("{}.jpeg", "é".repeat(300)));
        assert!(name.len() <= MAX_NAME && name.ends_with("é.jpeg"));
        assert_eq!(names(&"x".repeat(999)).len(), MAX_NAME);
        assert!(names(&format!("a.{}", "x".repeat(999))).len() <= MAX_NAME);
    }

    #[test]
    fn duplicates_are_numbered_before_the_extension() {
        assert_eq!(numbered("photo.jpg", 0), "photo.jpg");
        assert_eq!(numbered("photo.jpg", 2), "photo (2).jpg");
        assert_eq!(numbered("sauvegarde.tar.gz", 1), "sauvegarde (1).tar.gz");
        assert_eq!(numbered("LISEZMOI", 1), "LISEZMOI (1)");
        assert_eq!(numbered(".tar.gz", 1), ".tar (1).gz");
    }

    fn expected(name: &str, size: u64) -> Expected {
        Expected { path: safe_path(name).unwrap(), size, sha256: None, modified: None }
    }

    async fn store(
        folder: &Arc<Folder>,
        expected: Expected,
        data: &'static [u8],
    ) -> Result<PathBuf, Failure> {
        let writer = Writer::start(folder.clone(), expected);
        writer.push(Bytes::from_static(data)).await;
        writer.finish().await
    }

    fn content(path: &Path) -> usize {
        fs::read_dir(path).unwrap().count()
    }

    #[tokio::test]
    async fn nothing_is_overwritten() {
        let place = tempfile::tempdir().unwrap();
        fs::write(place.path().join("a.txt"), "à garder").unwrap();
        // Un lien symbolique cassé occupe aussi son nom.
        std::os::unix::fs::symlink("/nulle/part", place.path().join("a (1).txt")).unwrap();
        let folder = Arc::new(Folder::open(place.path()).unwrap());
        let path = store(&folder, expected("a.txt", 3), b"abc").await.unwrap();
        assert_eq!(path, place.path().join("a (2).txt"));
        assert_eq!(fs::read_to_string(place.path().join("a.txt")).unwrap(), "à garder");
        assert_eq!(fs::read(path).unwrap(), b"abc");
    }

    #[tokio::test]
    async fn an_incomplete_file_leaves_nothing() {
        let place = tempfile::tempdir().unwrap();
        let folder = Arc::new(Folder::open(place.path()).unwrap());
        assert_eq!(store(&folder, expected("d/a", 9), b"abc").await, Err(Failure::Interrupted));
        assert!(matches!(store(&folder, expected("d/a", 2), b"abc").await, Err(Failure::Other(_))));
        let wrong = Expected { sha256: Some("00".into()), ..expected("a", 3) };
        assert_eq!(store(&folder, wrong, b"abc").await, Err(Failure::Checksum));
        let writer = Writer::start(folder.clone(), expected("a", 3));
        writer.push(Bytes::from_static(b"abc")).await;
        let Writer { pieces, task } = writer;
        drop(pieces);
        assert_eq!(task.await.unwrap(), Err(Failure::Interrupted));
        assert_eq!(content(place.path()), 0);
    }

    #[test]
    fn without_anonymous_files_nothing_is_left_nor_overwritten() {
        let place = tempfile::tempdir().unwrap();
        fs::write(place.path().join("a"), "à garder").unwrap();
        let folder = Folder::open(place.path()).unwrap();
        let path = Unfinished::create_named(&folder).unwrap().name(&folder, &["a".to_owned()]).unwrap();
        assert_eq!(path, place.path().join("a (1)"));
        drop(Unfinished::create_named(&folder).unwrap());
        assert_eq!(content(place.path()), 2);
        // Un arrêt brutal laisse un fichier provisoire, effacé au lancement suivant.
        std::mem::forget(Unfinished::create_named(&folder).unwrap());
        assert_eq!(content(place.path()), 3);
        folder.clean();
        assert_eq!(content(place.path()), 2);
    }

    #[tokio::test]
    async fn a_sent_folder_is_a_new_folder() {
        let place = tempfile::tempdir().unwrap();
        fs::create_dir(place.path().join("été")).unwrap();
        let folder = Arc::new(Folder::open(place.path()).unwrap());
        let first = store(&folder, expected("été/a/1.txt", 1), b"1").await.unwrap();
        let second = store(&folder, expected("été/2.txt", 1), b"2").await.unwrap();
        assert_eq!(first, place.path().join("été (1)/a/1.txt"));
        assert_eq!(second, place.path().join("été (1)/2.txt"));
        assert_eq!(content(&place.path().join("été")), 0);
    }

    #[tokio::test]
    async fn dates_and_checksums_are_respected() {
        let place = tempfile::tempdir().unwrap();
        let folder = Arc::new(Folder::open(place.path()).unwrap());
        let file = Expected {
            sha256: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into()),
            modified: Some("2024-05-01T10:00:00Z".parse().unwrap()),
            ..expected("a", 3)
        };
        let path = store(&folder, file, b"abc").await.unwrap();
        let date = Timestamp::try_from(fs::metadata(path).unwrap().modified().unwrap()).unwrap();
        assert_eq!(date.to_string(), "2024-05-01T10:00:00Z");
    }
}

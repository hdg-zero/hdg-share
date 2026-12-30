//! Demandes et envois en cours. Ici se décide ce qui entre : un appareil n'est reconnu que par le certificat
//! de sa connexion, et chaque fichier que par le jeton remis à cet appareil.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    net::Ipv4Addr,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use hyper::StatusCode;
use jiff::Timestamp;
use tokio::{
    sync::{Notify, oneshot},
    task::spawn_local,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

use super::{
    Agent, clipboard,
    disk::{Expected, Failure, Folder, Writer, safe_path},
    messages, now, random_id,
};
use crate::{
    model::{Decision, Received, Request, Transfer},
    protocol::{
        dto::{Accepted, Device, Offer},
        server::{Content, Peer, Receiver, Refusal, Upload},
    },
    text,
};

/// Temps laissé pour répondre à une demande.
const PATIENCE: Duration = Duration::from_secs(120);
/// Demandes affichées à la fois.
const MAX_REQUESTS: usize = 5;
/// Après ce nombre de refus, une adresse ne peut plus demander pendant `QUIET`.
const MAX_REFUSALS: u32 = 3;
const QUIET: Duration = Duration::from_secs(600);
/// Sans fichier en cours pendant ce temps, l'envoi est considéré comme abandonné.
const IDLE: Duration = Duration::from_secs(30);
/// Nombre d'essais d'un fichier dont le contenu arrive abîmé.
const MAX_ATTEMPTS: u8 = 3;
/// Noms montrés avec une demande.
const SHOWN_FILES: usize = 20;

#[derive(Default)]
pub(super) struct Inbox {
    next: Cell<u64>,
    requests: RefCell<BTreeMap<u64, Pending>>,
    sessions: RefCell<HashMap<String, Rc<Session>>>,
    refusals: RefCell<HashMap<Ipv4Addr, (u32, Instant)>>,
}

struct Pending {
    view: Request,
    answer: oneshot::Sender<Decision>,
}

struct Session {
    id: u64,
    fingerprint: String,
    device: String,
    folder: Arc<Folder>,
    files: RefCell<HashMap<String, Incoming>>,
    size: u64,
    /// Octets reçus, y compris ceux des fichiers en cours.
    done: Cell<u64>,
    active: Cell<usize>,
    current: RefCell<String>,
    received: RefCell<Vec<PathBuf>>,
    failure: RefCell<Option<Failure>>,
    changed: Notify,
    cancelled: CancellationToken,
}

struct Incoming {
    token: String,
    path: Vec<String>,
    size: u64,
    sha256: Option<String>,
    modified: Option<Timestamp>,
    attempts: u8,
    status: Status,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Waiting,
    Active,
    Over,
}

/// Bilan d'un envoi, pour sa notification.
pub(super) struct Summary {
    pub(super) device: String,
    pub(super) received: Vec<PathBuf>,
    pub(super) expected: usize,
    pub(super) size: u64,
    pub(super) failure: Option<Failure>,
}

fn refuse<T>(status: StatusCode, message: &str) -> Result<T, Refusal> {
    Err(Refusal::new(status, message))
}

impl Inbox {
    pub(super) fn number(&self) -> u64 {
        self.next.set(self.next.get() + 1);
        self.next.get()
    }

    pub(super) fn requests(&self) -> Vec<Request> {
        self.requests.borrow().values().map(|pending| pending.view.clone()).collect()
    }

    pub(super) fn transfers(&self) -> Vec<Transfer> {
        let mut transfers: Vec<Transfer> =
            self.sessions.borrow().values().map(|session| session.view()).collect();
        transfers.sort_unstable_by_key(|transfer| transfer.id);
        transfers
    }

    /// Répond à une demande, ou à la plus ancienne.
    pub(super) fn answer(&self, id: Option<u64>, decision: Decision) -> anyhow::Result<()> {
        let mut requests = self.requests.borrow_mut();
        let id = id.or_else(|| requests.keys().next().copied());
        let pending = id.and_then(|id| requests.remove(&id));
        let pending = pending.ok_or_else(|| anyhow::anyhow!("cette demande n'attend plus de réponse"))?;
        // Si le téléphone vient de raccrocher, il n'y a plus personne à qui répondre.
        let _ = pending.answer.send(decision);
        Ok(())
    }

    pub(super) fn cancel(&self, id: u64) -> anyhow::Result<()> {
        let sessions = self.sessions.borrow();
        let session = sessions.values().find(|session| session.id == id);
        session.ok_or_else(|| anyhow::anyhow!("cet envoi est terminé"))?.cancelled.cancel();
        Ok(())
    }

    /// Coupe tout ce que fait un appareil, qui vient d'être retiré.
    pub(super) fn drop_device(&self, fingerprint: &str) {
        for session in self.sessions.borrow().values().filter(|session| session.fingerprint == fingerprint) {
            session.cancelled.cancel();
        }
    }

    fn is_quiet(&self, ip: Ipv4Addr) -> bool {
        let mut refusals = self.refusals.borrow_mut();
        refusals.retain(|_, (_, last)| last.elapsed() < QUIET);
        refusals.get(&ip).is_some_and(|&(count, _)| count >= MAX_REFUSALS)
    }

    fn refused(&self, ip: Ipv4Addr) {
        let mut refusals = self.refusals.borrow_mut();
        let entry = refusals.entry(ip).or_insert((0, Instant::now()));
        *entry = (entry.0 + 1, Instant::now());
    }
}

impl Session {
    fn view(&self) -> Transfer {
        let files = self.files.borrow();
        Transfer {
            id: self.id,
            outgoing: false,
            waiting: false,
            device: self.device.clone(),
            file: self.current.borrow().clone(),
            files: files.len(),
            files_done: self.received.borrow().len(),
            size: self.size,
            done: self.done.get(),
        }
    }

    fn is_over(&self) -> bool {
        self.files.borrow().values().all(|file| file.status == Status::Over)
    }

    fn set_status(&self, file: &str, status: Status) {
        if let Some(file) = self.files.borrow_mut().get_mut(file) {
            file.status = status;
        }
        self.changed.notify_one();
    }
}

/// Retire la demande dès que l'on cesse de l'attendre : réponse, délai dépassé ou téléphone parti.
struct Asked {
    agent: Rc<Agent>,
    id: u64,
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.agent.inbox.requests.borrow_mut().remove(&self.id);
        self.agent.touch();
        let (agent, id) = (self.agent.clone(), self.id);
        spawn_local(async move { agent.notifications.close(&super::notify::Subject::Request(id)).await });
    }
}

/// Fichier en cours de réception. S'il n'aboutit pas, le téléphone peut le renvoyer.
struct Receiving {
    session: Rc<Session>,
    file: String,
    size: u64,
    over: bool,
}

impl Receiving {
    fn add(&mut self, bytes: usize) {
        self.size += bytes as u64;
        self.session.done.set(self.session.done.get() + bytes as u64);
    }
}

impl Drop for Receiving {
    fn drop(&mut self) {
        self.session.active.set(self.session.active.get() - 1);
        if self.over {
            self.session.set_status(&self.file, Status::Over);
        } else {
            self.session.done.set(self.session.done.get() - self.size);
            self.session.set_status(&self.file, Status::Waiting);
        }
    }
}

impl Agent {
    /// Demande à l'utilisateur. Rend `true` si l'envoi est accepté.
    async fn ask(
        self: &Rc<Self>,
        peer: &Peer,
        fingerprint: &str,
        name: &str,
        offer: &Offer,
    ) -> Result<bool, Refusal> {
        if self.inbox.is_quiet(peer.ip) {
            return Ok(false);
        }
        {
            let requests = self.inbox.requests.borrow();
            if requests.values().any(|pending| pending.view.fingerprint == fingerprint) {
                return refuse(StatusCode::CONFLICT, "Une demande attend déjà une réponse sur l'ordinateur");
            }
            if requests.len() >= MAX_REQUESTS {
                return refuse(StatusCode::TOO_MANY_REQUESTS, "Trop de demandes attendent une réponse");
            }
        }
        let request = Request {
            id: self.inbox.number(),
            name: name.to_owned(),
            fingerprint: fingerprint.to_owned(),
            address: peer.ip.to_string(),
            summary: messages::summary(offer),
            files: if offer.message().is_some() { Vec::new() } else { file_names(offer) },
            impostor: self
                .store
                .borrow()
                .devices()
                .iter()
                .any(|device| messages::same_name(&device.name, name)),
        };
        let (answer, answered) = oneshot::channel();
        let asked = Asked { agent: self.clone(), id: request.id };
        self.inbox.requests.borrow_mut().insert(request.id, Pending { view: request.clone(), answer });
        self.touch();
        self.tell(messages::request(&request));
        let decision = timeout(PATIENCE, answered).await;
        drop(asked);
        match decision {
            Ok(Ok(Decision::Accept)) => Ok(true),
            Ok(Ok(Decision::Approve)) => {
                let approved = self.store.borrow_mut().approve(fingerprint, name, &now());
                approved.map_err(|error| {
                    eprintln!("approbation : {error:#}");
                    Refusal::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "L'ordinateur n'a pas pu retenir cet appareil",
                    )
                })?;
                self.touch();
                Ok(true)
            }
            Ok(Ok(Decision::Refuse)) => {
                self.inbox.refused(peer.ip);
                Ok(false)
            }
            // Sans réponse, ou annulée par le téléphone.
            Ok(Err(_)) | Err(_) => Ok(false),
        }
    }

    async fn receive_text(self: &Rc<Self>, name: &str, message: String) -> Result<(), Refusal> {
        let (count, link) = (message.chars().count(), text::Link::read(&message));
        match clipboard::copy(message).await {
            Ok(()) => {
                self.tell(messages::copied(name, count, link));
                Ok(())
            }
            Err(error) => {
                eprintln!("presse-papiers : {error:#}");
                self.tell(messages::not_copied(name, &format!("{error:#}")));
                refuse(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Le presse-papiers de l'ordinateur est indisponible",
                )
            }
        }
    }

    fn open_session(
        self: &Rc<Self>,
        fingerprint: &str,
        name: &str,
        offer: Offer,
    ) -> Result<Accepted, Refusal> {
        let files: Option<HashMap<String, Incoming>> = offer
            .files
            .into_iter()
            .map(|(id, file)| {
                let modified = file.metadata.and_then(|metadata| metadata.modified);
                let incoming = Incoming {
                    token: random_id(),
                    path: safe_path(&file.file_name)?,
                    size: file.size,
                    sha256: file.sha256.filter(|sum| !sum.is_empty()),
                    modified: modified.and_then(|date| date.parse().ok()),
                    attempts: 0,
                    status: Status::Waiting,
                };
                Some((id, incoming))
            })
            .collect();
        let files = files.filter(|files| !files.is_empty());
        let size =
            files.as_ref().and_then(|files| files.values().try_fold(0_u64, |sum, f| sum.checked_add(f.size)));
        let (Some(files), Some(size)) = (files, size) else {
            return refuse(StatusCode::BAD_REQUEST, "Envoi illisible");
        };
        let opened = Folder::open(&self.settings.folder).and_then(|folder| Ok((folder.free()?, folder)));
        let (free, folder) = opened.map_err(|error| {
            eprintln!("dossier de réception : {error}");
            self.tell(messages::no_folder(&self.settings.folder, &error));
            Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "Le dossier de réception est inaccessible")
        })?;
        if size > free {
            self.tell(messages::too_big(name, size, free));
            return refuse(StatusCode::INSUFFICIENT_STORAGE, "Il n'y a pas assez de place sur l'ordinateur");
        }
        let tokens = files.iter().map(|(id, file)| (id.clone(), file.token.clone())).collect();
        let session = Rc::new(Session {
            id: self.inbox.number(),
            fingerprint: fingerprint.to_owned(),
            device: name.to_owned(),
            folder: Arc::new(folder),
            files: RefCell::new(files),
            size,
            done: Cell::default(),
            active: Cell::default(),
            current: RefCell::default(),
            received: RefCell::default(),
            failure: RefCell::default(),
            changed: Notify::default(),
            cancelled: CancellationToken::new(),
        });
        let key = random_id();
        self.inbox.sessions.borrow_mut().insert(key.clone(), session.clone());
        self.touch();
        spawn_local(self.clone().follow(key.clone(), session));
        Ok(Accepted { session_id: key, files: tokens })
    }

    /// Attend la fin d'un envoi, quelle qu'elle soit, puis en rend compte.
    async fn follow(self: Rc<Self>, key: String, session: Rc<Session>) {
        while !session.is_over() && !session.cancelled.is_cancelled() {
            let idle = session.active.get() == 0;
            tokio::select! {
                () = session.changed.notified() => {}
                () = session.cancelled.cancelled() => {}
                () = tokio::time::sleep(IDLE), if idle => break,
            }
        }
        self.inbox.sessions.borrow_mut().remove(&key);
        session.cancelled.cancel();
        // Un fichier complet a pu être en train de recevoir son nom.
        while session.active.get() > 0 {
            session.changed.notified().await;
        }
        let summary = Summary {
            device: session.device.clone(),
            received: session.received.take(),
            expected: session.files.borrow().len(),
            size: session.done.get(),
            failure: session.failure.take(),
        };
        if let Err(error) = self.store.borrow().save() {
            eprintln!("historique : {error:#}");
        }
        self.touch();
        // Rien reçu et aucune panne : l'envoi a été annulé, d'un côté ou de l'autre.
        if !summary.received.is_empty() || summary.failure.is_some() {
            self.tell(messages::received(&summary));
        }
    }

    /// Reçoit le contenu d'un fichier. Rend l'erreur telle que l'envoi la retiendra.
    async fn receive_file(
        self: &Rc<Self>,
        mut current: Receiving,
        expected: Expected,
        mut content: Content,
    ) -> Result<(), Failure> {
        let session = current.session.clone();
        let writer = Writer::start(session.folder.clone(), expected);
        loop {
            let data = tokio::select! {
                () = session.cancelled.cancelled() => return Err(Failure::Interrupted),
                data = content.next() => data.map_err(|_| Failure::Interrupted)?,
            };
            let Some(data) = data else { break };
            current.add(data.len());
            self.progress();
            if !writer.push(data).await {
                break;
            }
        }
        // Tout est là : la suite aboutit même si le téléphone raccroche maintenant.
        let agent = self.clone();
        let end = spawn_local(async move {
            let result = writer.finish().await;
            match &result {
                Ok(path) => agent.record(&current, path),
                // Inutile de réessayer si le disque est plein.
                Err(Failure::Full) => current.over = true,
                Err(_) => {}
            }
            current.over |= result.is_ok();
            drop(current);
            result.map(drop)
        });
        end.await.unwrap_or_else(|error| Err(Failure::Other(error.to_string())))
    }

    fn record(&self, current: &Receiving, path: &std::path::Path) {
        let session = &current.session;
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.store.borrow_mut().received(Received {
            id: 0,
            name,
            path: path.to_string_lossy().into_owned(),
            size: current.size,
            device: session.device.clone(),
            date: now(),
        });
        session.received.borrow_mut().push(path.to_owned());
        self.touch();
    }
}

fn file_names(offer: &Offer) -> Vec<String> {
    let mut names: Vec<String> = offer.files.values().map(|file| text::clean(&file.file_name, 80)).collect();
    names.sort_unstable();
    names.truncate(SHOWN_FILES);
    names
}

impl Receiver for Rc<Agent> {
    fn local(&self) -> Device {
        self.presentation()
    }

    fn offer_limit(&self, peer: &Peer) -> usize {
        let store = self.store.borrow();
        let approved =
            peer.fingerprint.as_ref().is_some_and(|fingerprint| store.device(fingerprint).is_some());
        if approved { 16 << 20 } else { 1 << 20 }
    }

    fn register(&self, peer: &Peer, device: &Device) {
        self.contacted(peer.ip);
        match &peer.fingerprint {
            Some(proven) if proven.eq_ignore_ascii_case(&device.fingerprint) => self.met(peer.ip, device),
            Some(_) => {}
            // Une ancienne version ne montre pas son certificat ici, mais le montre si on l'appelle.
            None => {
                let Some(network) = self.network_of(peer.ip) else { return };
                if self.should_greet(&network, peer.ip, device) {
                    let (agent, ip, device) = (self.clone(), peer.ip, device.clone());
                    spawn_local(async move { agent.greet(&network, ip, &device).await });
                }
            }
        }
    }

    async fn prepare(&self, peer: &Peer, offer: Offer) -> Result<Option<Accepted>, Refusal> {
        self.contacted(peer.ip);
        let Some(fingerprint) = peer.fingerprint.as_deref() else {
            return refuse(
                StatusCode::FORBIDDEN,
                "LocalSend n'a pas présenté son certificat : mettez-le à jour",
            );
        };
        if !offer.info.fingerprint.eq_ignore_ascii_case(fingerprint) {
            return refuse(StatusCode::FORBIDDEN, "Cet appareil n'a pas l'identité qu'il annonce");
        }
        if self.store.borrow().paused() {
            return refuse(StatusCode::FORBIDDEN, "La réception est en pause sur l'ordinateur");
        }
        self.met(peer.ip, &offer.info);
        let name = text::device_name(&offer.info.alias);
        let approved = self.store.borrow().device(fingerprint).is_some();
        if !approved && !self.ask(peer, fingerprint, &name, &offer).await? {
            return refuse(StatusCode::FORBIDDEN, "Refusé");
        }
        self.store.borrow_mut().used(fingerprint, &name, &now());
        if let Some(message) = offer.message() {
            self.receive_text(&name, message.to_owned()).await?;
            if let Err(error) = self.store.borrow().save() {
                eprintln!("appareils : {error:#}");
            }
            self.touch();
            return Ok(None);
        }
        self.open_session(fingerprint, &name, offer).map(Some)
    }

    async fn upload(&self, peer: &Peer, upload: Upload, content: Content) -> Result<(), Refusal> {
        let session = self.inbox.sessions.borrow().get(&upload.session).cloned();
        let session = session.filter(|session| Some(&session.fingerprint) == peer.fingerprint.as_ref());
        let Some(session) = session else { return refuse(StatusCode::FORBIDDEN, "Cet envoi est terminé") };
        let expected = {
            let mut files = session.files.borrow_mut();
            let file = files.get_mut(&upload.file).filter(|file| {
                file.status == Status::Waiting
                    && aws_lc_rs::constant_time::verify_slices_are_equal(
                        file.token.as_bytes(),
                        upload.token.as_bytes(),
                    )
                    .is_ok()
            });
            let Some(file) = file else { return refuse(StatusCode::FORBIDDEN, "Fichier inattendu") };
            file.status = Status::Active;
            file.attempts += 1;
            Expected {
                path: file.path.clone(),
                size: file.size,
                sha256: file.sha256.clone(),
                modified: file.modified,
            }
        };
        session.active.set(session.active.get() + 1);
        session.current.replace(expected.path.last().cloned().unwrap_or_default());
        session.changed.notify_one();
        let current = Receiving { session: session.clone(), file: upload.file.clone(), size: 0, over: false };
        let Err(failure) = self.receive_file(current, expected, content).await else { return Ok(()) };
        let refusal = match &failure {
            Failure::Full => {
                Refusal::new(StatusCode::INSUFFICIENT_STORAGE, "Il n'y a plus de place sur l'ordinateur")
            }
            Failure::Checksum => {
                Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "Fichier abîmé pendant l'envoi")
            }
            Failure::Interrupted => Refusal::new(StatusCode::BAD_REQUEST, "Envoi interrompu"),
            Failure::Other(error) => {
                eprintln!("écriture d'un fichier : {error}");
                Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "L'ordinateur n'a pas pu écrire ce fichier")
            }
        };
        let attempts = session.files.borrow().get(&upload.file).map_or(0, |file| file.attempts);
        if attempts >= MAX_ATTEMPTS || matches!(failure, Failure::Other(_)) {
            session.set_status(&upload.file, Status::Over);
        }
        if failure != Failure::Interrupted {
            session.failure.replace(Some(failure));
        }
        Err(refusal)
    }

    fn cancel(&self, peer: &Peer, session: Option<&str>) {
        let Some(fingerprint) = peer.fingerprint.as_ref() else { return };
        if let Some(session) = session {
            self.outbox.stopped_by(fingerprint, session);
        }
        // Avant l'accord, le téléphone ne connaît pas encore le numéro de l'envoi.
        self.inbox.requests.borrow_mut().retain(|_, pending| pending.view.fingerprint != *fingerprint);
        let sessions = self.inbox.sessions.borrow();
        if let Some(session) =
            session.and_then(|id| sessions.get(id)).filter(|s| s.fingerprint == *fingerprint)
        {
            session.cancelled.cancel();
        }
    }
}

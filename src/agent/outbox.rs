//! Envois depuis ce poste. Le contenu ne part que vers l'appareil dont l'empreinte a été choisie : la connexion
//! échoue avant le premier octet si le certificat est un autre.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, VecDeque},
    fmt, io,
    pin::pin,
    rc::Rc,
    time::Duration,
};

use anyhow::ensure;
use hyper::StatusCode;
use tokio::{
    sync::{Notify, Semaphore},
    task::spawn_local,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

use super::{
    Agent, clipboard, messages,
    nearby::Reachable,
    now,
    parcel::{Item, Parcel, Reading},
};
use crate::{
    ipc::Content,
    model::{Sent, Transfer},
    protocol::client::{self, Connection},
    text::{self, short_fingerprint},
};

/// Temps laissé pour accepter sur l'autre appareil, puis pour qu'un fichier avance ou finisse d'être rangé.
const PATIENCE: Duration = Duration::from_secs(300);
/// Envois en cours ou en attente.
const MAX_TRANSFERS: usize = 32;
/// Bilans gardés, en mémoire seulement.
const HISTORY: usize = 20;

#[derive(Default)]
pub(super) struct Outbox {
    transfers: RefCell<BTreeMap<u64, Rc<Outgoing>>>,
    sent: RefCell<VecDeque<Sent>>,
    /// Un téléphone ne prend qu'un envoi à la fois : les suivants attendent leur tour.
    turns: RefCell<HashMap<String, Rc<Semaphore>>>,
}

struct Outgoing {
    id: u64,
    to: Reachable,
    parcel: Parcel,
    /// Numéro donné par l'autre appareil, une fois l'envoi accepté.
    session: RefCell<Option<String>>,
    /// Fichiers qu'il a acceptés.
    expected: Cell<usize>,
    files_done: Cell<usize>,
    done: Cell<u64>,
    current: RefCell<String>,
    progress: Notify,
    stop: RefCell<Option<Failure>>,
    stopped: CancellationToken,
}

/// Pourquoi tout n'est pas arrivé.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Unreachable,
    NoAnswer,
    Refused,
    NothingAccepted,
    Busy,
    Pin,
    TooMany,
    /// Coupure, d'un réseau ou d'un appareil.
    Interrupted,
    Left,
    /// Interrompu ici.
    Cancelled,
    /// Interrompu sur l'autre appareil.
    Stopped,
    /// Fichier illisible ici.
    Unreadable(String, io::ErrorKind),
    /// Fichier, ou envoi entier, que l'autre appareil n'a pas pu prendre.
    Status(Option<String>, u16),
}

impl fmt::Display for Failure {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(match self {
            Self::Unreachable => "L'appareil ne répond pas : ouvrez LocalSend dessus.",
            Self::NoAnswer => "Personne n'a répondu sur l'appareil.",
            Self::Refused => "Refusé sur l'appareil.",
            Self::NothingAccepted => "Aucun fichier n'a été accepté.",
            Self::Busy => "L'appareil est occupé par un autre envoi.",
            Self::Pin => "L'appareil demande un code PIN, que hdg-share ne sait pas donner : retirez-le dans les réglages de LocalSend.",
            Self::TooMany => "L'appareil a reçu trop de demandes : réessayez plus tard.",
            Self::Interrupted => "La connexion a été coupée.",
            Self::Left => "Le réseau a changé.",
            Self::Cancelled => "Interrompu.",
            Self::Stopped => "Interrompu sur l'appareil.",
            Self::Unreadable(name, io::ErrorKind::UnexpectedEof) => {
                return write!(to, "« {name} » a changé pendant l'envoi.");
            }
            Self::Unreadable(name, io::ErrorKind::NotFound) => {
                return write!(to, "« {name} » n'existe plus.");
            }
            Self::Unreadable(name, _) => return write!(to, "« {name} » n'a pas pu être lu."),
            Self::Status(Some(name), status) => {
                return write!(to, "L'appareil n'a pas pu enregistrer « {name} » (erreur {status}).");
            }
            Self::Status(None, status) => {
                return write!(to, "L'appareil a répondu par une erreur ({status}).");
            }
        })
    }
}

impl Outbox {
    pub(super) fn transfers(&self) -> Vec<Transfer> {
        self.transfers.borrow().values().map(|outgoing| outgoing.view()).collect()
    }

    pub(super) fn sent(&self) -> Vec<Sent> {
        self.sent.borrow().iter().cloned().collect()
    }

    /// `false` si ce numéro n'est pas celui d'un envoi depuis ce poste.
    pub(super) fn cancel(&self, id: u64) -> bool {
        let transfers = self.transfers.borrow();
        transfers.get(&id).inspect(|outgoing| outgoing.stop(Failure::Cancelled)).is_some()
    }

    /// L'autre appareil interrompt l'envoi qu'il recevait.
    pub(super) fn stopped_by(&self, fingerprint: &str, session: &str) {
        for outgoing in self.transfers.borrow().values() {
            if outgoing.to.target.fingerprint == fingerprint
                && outgoing.session.borrow().as_deref() == Some(session)
            {
                outgoing.stop(Failure::Stopped);
            }
        }
    }

    fn turn(&self, fingerprint: &str) -> Rc<Semaphore> {
        let mut turns = self.turns.borrow_mut();
        turns.retain(|_, turn| Rc::strong_count(turn) > 1);
        turns.entry(fingerprint.to_owned()).or_insert_with(|| Rc::new(Semaphore::new(1))).clone()
    }
}

impl Outgoing {
    fn view(&self) -> Transfer {
        let text = self.parcel.is_text();
        Transfer {
            id: self.id,
            outgoing: true,
            waiting: self.session.borrow().is_none(),
            device: self.to.name.clone(),
            file: if text { String::new() } else { self.current.borrow().clone() },
            files: self.expected.get(),
            files_done: self.files_done.get(),
            size: self.parcel.size,
            done: self.done.get(),
        }
    }

    fn stop(&self, why: Failure) {
        self.stop.borrow_mut().get_or_insert(why);
        self.stopped.cancel();
    }
}

impl Agent {
    /// Commence un envoi et rend son numéro. La suite se lit dans l'état.
    pub(super) async fn send(
        self: &Rc<Self>,
        device: &str,
        confirmed: bool,
        content: Content,
    ) -> anyhow::Result<u64> {
        let to = self.reach(device)?;
        ensure!(
            to.approved || confirmed,
            "« {} » n'est pas approuvé : vérifiez son empreinte, {}",
            to.name,
            short_fingerprint(device)
        );
        ensure!(self.outbox.transfers.borrow().len() < MAX_TRANSFERS, "trop d'envois attendent déjà");
        let parcel = match content {
            Content::Files(paths) => Parcel::files(paths).await?,
            Content::Text(text) => Parcel::text(text)?,
            Content::Clipboard => Parcel::text(clipboard::read().await?)?,
        };
        let outgoing = Rc::new(Outgoing {
            id: self.inbox.number(),
            to,
            expected: Cell::new(parcel.items.len()),
            current: RefCell::new(parcel.summary()),
            parcel,
            session: RefCell::default(),
            files_done: Cell::default(),
            done: Cell::default(),
            progress: Notify::default(),
            stop: RefCell::default(),
            stopped: CancellationToken::new(),
        });
        let id = outgoing.id;
        self.outbox.transfers.borrow_mut().insert(id, outgoing.clone());
        spawn_local(self.clone().deliver(outgoing));
        Ok(id)
    }

    /// Mène un envoi à sa fin, quelle qu'elle soit, puis en rend compte.
    async fn deliver(self: Rc<Self>, outgoing: Rc<Outgoing>) {
        let result = tokio::select! {
            biased;
            () = outgoing.stopped.cancelled() => {
                Err(outgoing.stop.borrow().clone().unwrap_or(Failure::Cancelled))
            }
            () = outgoing.to.leaving.cancelled() => Err(Failure::Left),
            result = self.transmit(&outgoing) => result,
        };
        let target = &outgoing.to.target;
        // L'autre appareil attendrait encore une décision, ou la suite.
        if matches!(result, Err(Failure::Cancelled | Failure::NoAnswer | Failure::Unreadable(..))) {
            let (agent, target) = (self.clone(), target.clone());
            let session = outgoing.session.borrow().clone();
            spawn_local(async move { client::cancel(&agent.identity, &target, session.as_deref()).await });
        }
        if result == Err(Failure::Unreachable) {
            self.lose_device(&target.fingerprint);
        }
        let sent = Sent {
            id: outgoing.id,
            device: outgoing.to.name.clone(),
            summary: outgoing.parcel.summary(),
            files: outgoing.expected.get(),
            files_done: outgoing.files_done.get(),
            size: outgoing.done.get(),
            date: now(),
            error: result.as_ref().err().map(ToString::to_string),
        };
        self.outbox.transfers.borrow_mut().remove(&outgoing.id);
        {
            let mut history = self.outbox.sent.borrow_mut();
            history.push_front(sent.clone());
            history.truncate(HISTORY);
        }
        self.touch();
        if result != Err(Failure::Cancelled) {
            self.tell(messages::sent(&sent));
        }
    }

    async fn transmit(self: &Rc<Self>, outgoing: &Rc<Outgoing>) -> Result<(), Failure> {
        let target = &outgoing.to.target;
        let turn = self.outbox.turn(&target.fingerprint);
        let _turn = turn.acquire().await;
        let open = || Connection::open(&self.identity, target);
        let mut connection = open().await.map_err(|error| {
            eprintln!("envoi vers {} : {error:#}", target.address);
            Failure::Unreachable
        })?;
        let offer = outgoing.parcel.offer(self.presentation());
        let answer = timeout(PATIENCE, connection.prepare(&offer)).await.map_err(|_| Failure::NoAnswer)?;
        drop(offer);
        let accepted = answer.map_err(|failure| match failure {
            client::Failure::Status(StatusCode::UNAUTHORIZED) => Failure::Pin,
            client::Failure::Status(StatusCode::FORBIDDEN) => Failure::Refused,
            client::Failure::Status(StatusCode::CONFLICT) => Failure::Busy,
            client::Failure::Status(StatusCode::TOO_MANY_REQUESTS) => Failure::TooMany,
            client::Failure::Status(status) => Failure::Status(None, status.as_u16()),
            client::Failure::Lost(error) => {
                eprintln!("envoi vers {} : {error:#}", target.address);
                Failure::Interrupted
            }
        })?;
        let Some(accepted) = accepted else {
            // Un texte arrive avec la demande.
            if !outgoing.parcel.is_text() {
                return Err(Failure::NothingAccepted);
            }
            outgoing.done.set(outgoing.parcel.size);
            outgoing.files_done.set(1);
            return Ok(());
        };
        let items: Vec<_> = (0..)
            .zip(&outgoing.parcel.items)
            .filter_map(|(rank, item): (usize, _)| {
                let id = rank.to_string();
                let token = accepted.files.get(&id)?.clone();
                Some((id, token, item))
            })
            .collect();
        outgoing.session.replace(Some(accepted.session_id.clone()));
        if items.is_empty() {
            return Err(Failure::NothingAccepted);
        }
        outgoing.expected.set(items.len());
        self.touch();
        let mut result = Ok(());
        for (id, token, item) in items {
            let name = item.name.rsplit('/').next().unwrap_or_default();
            outgoing.current.replace(text::clean(name, 80));
            let before = outgoing.done.get();
            let mut again = true;
            let failure = loop {
                // Le téléphone peut fermer la connexion entre deux fichiers, et une coupure brève se rattrape.
                if !connection.is_open().await {
                    connection = open().await.map_err(|_| Failure::Interrupted)?;
                }
                let sent = self.upload(outgoing, &mut connection, &accepted.session_id, &id, &token, item);
                let failure = sent.await.err();
                if failure.is_some() {
                    outgoing.done.set(before);
                }
                if failure != Some(Failure::Interrupted) || !std::mem::take(&mut again) {
                    break failure;
                }
            };
            match failure {
                None => outgoing.files_done.set(outgoing.files_done.get() + 1),
                // Un seul fichier est en cause : les autres partent quand même.
                Some(failure @ (Failure::Unreadable(..) | Failure::Status(..))) => {
                    if !matches!(result, Err(Failure::Unreadable(..))) {
                        result = Err(failure);
                    }
                }
                Some(failure) => return Err(failure),
            }
            self.progress();
        }
        result
    }

    async fn upload(
        self: &Rc<Self>,
        outgoing: &Rc<Outgoing>,
        connection: &mut Connection,
        session: &str,
        id: &str,
        token: &str,
        item: &Item,
    ) -> Result<(), Failure> {
        let name = || outgoing.current.borrow().clone();
        let Reading { chunks, end } = item.read();
        let (agent, counted) = (self.clone(), outgoing.clone());
        let sent = move |bytes: usize| {
            counted.done.set(counted.done.get() + bytes as u64);
            counted.progress.notify_one();
            agent.progress();
        };
        let content = client::Content::Stream { chunks, left: item.size, sent: Box::new(sent) };
        let result = {
            let mut upload = pin!(connection.upload(session, id, token, content));
            loop {
                tokio::select! {
                    result = &mut upload => break result,
                    () = outgoing.progress.notified() => {}
                    () = sleep(PATIENCE) => return Err(Failure::Interrupted),
                }
            }
        };
        match result {
            Ok(()) => Ok(()),
            // L'envoi n'existe plus de l'autre côté.
            Err(client::Failure::Status(StatusCode::FORBIDDEN | StatusCode::CONFLICT)) => {
                Err(Failure::Stopped)
            }
            Err(client::Failure::Status(status)) => Err(Failure::Status(Some(name()), status.as_u16())),
            Err(client::Failure::Lost(_)) => match end.await {
                Ok(Err(error)) => Err(Failure::Unreadable(name(), error.kind())),
                _ => Err(Failure::Interrupted),
            },
        }
    }
}

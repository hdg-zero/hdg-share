//! Notifications du bureau (`org.freedesktop.Notifications`).
//!
//! Le serveur peut manquer, démarrer après le service ou redémarrer : ce qui n'a pas pu être montré attend
//! son retour. Les textes sont échappés ici, si le serveur interprète un balisage.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
};

use zbus::{Connection, MatchRule, Message as BusMessage, Variant, message::Type};

use crate::text::{Link, escape};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// Au-delà, les plus anciennes sont abandonnées.
const MAX_WAITING: usize = 20;

/// Ce sur quoi porte une notification, et ce que ses boutons feront.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Subject {
    Request(u64),
    File(PathBuf),
    Files(PathBuf),
    Link(Link),
    Network(String),
    Information,
}

pub(super) struct Note {
    pub(super) subject: Subject,
    pub(super) icon: &'static str,
    pub(super) title: String,
    pub(super) body: String,
    /// Clé et libellé. La clé « default » est aussi celle d'un clic sur la notification.
    pub(super) buttons: Vec<(&'static str, &'static str)>,
    /// Reste à l'écran jusqu'à la réponse.
    pub(super) question: bool,
}

struct Shown {
    note: Note,
    /// Absent tant qu'aucun serveur ne l'a prise.
    id: Option<u32>,
}

pub(super) struct Notifications {
    session: Connection,
    shown: RefCell<HashMap<u64, Shown>>,
    next: Cell<u64>,
    /// Aucun serveur n'a pris la dernière notification.
    missing: Cell<bool>,
}

/// Ce que dit le serveur.
pub(super) enum Event {
    Pressed { id: u32, key: String },
    Closed { id: u32 },
    Started,
    Stopped,
}

impl Notifications {
    pub(super) fn new(session: Connection) -> Self {
        Self { session, shown: RefCell::default(), next: Cell::default(), missing: Cell::default() }
    }

    pub(super) fn missing(&self) -> bool {
        self.missing.get()
    }

    pub(super) async fn show(&self, note: Note) {
        let key = self.next.replace(self.next.get() + 1);
        self.keep(key, note);
        self.send(key).await;
    }

    fn keep(&self, key: u64, note: Note) {
        let mut shown = self.shown.borrow_mut();
        shown.insert(key, Shown { note, id: None });
        let mut waiting: Vec<u64> =
            shown.iter().filter(|(_, shown)| shown.id.is_none()).map(|(&key, _)| key).collect();
        waiting.sort_unstable();
        for key in waiting.iter().rev().skip(MAX_WAITING) {
            shown.remove(key);
        }
    }

    /// Retire les notifications d'un sujet qui n'attend plus rien.
    pub(super) async fn close(&self, subject: &Subject) {
        let mut closed = Vec::new();
        self.shown.borrow_mut().retain(|_, shown| {
            let same = shown.note.subject == *subject;
            if same {
                closed.extend(shown.id);
            }
            !same
        });
        for id in closed {
            let _ = self.call("CloseNotification", &id).await;
        }
    }

    /// Un nouveau serveur ne connaît pas les notifications de l'ancien : seules celles qui attendaient, et
    /// les questions encore ouvertes, lui sont confiées.
    pub(super) async fn started(&self) {
        let mut keys: Vec<u64> = {
            let mut shown = self.shown.borrow_mut();
            shown.retain(|_, shown| shown.id.is_none() || shown.note.question);
            shown.iter_mut().for_each(|(_, shown)| shown.id = None);
            shown.keys().copied().collect()
        };
        keys.sort_unstable();
        for key in keys {
            self.send(key).await;
        }
    }

    /// Sujet de la notification dont un bouton est pressé. Elle est alors oubliée.
    pub(super) fn take(&self, id: u32) -> Option<Subject> {
        let mut shown = self.shown.borrow_mut();
        let key = *shown.iter().find(|(_, shown)| shown.id == Some(id))?.0;
        shown.remove(&key).map(|shown| shown.note.subject)
    }

    async fn send(&self, key: u64) {
        let result = self.try_send(key).await;
        self.missing.set(result.is_err());
        let id = match result {
            Ok(Some(id)) => id,
            Ok(None) => return,
            Err(error) => return eprintln!("notification en attente d'un serveur : {error}"),
        };
        let kept = self.shown.borrow_mut().get_mut(&key).map(|shown| shown.id = Some(id)).is_some();
        if !kept {
            // Devenue sans objet pendant l'envoi.
            let _ = self.call("CloseNotification", &id).await;
        }
    }

    async fn try_send(&self, key: u64) -> zbus::Result<Option<u32>> {
        let capabilities: Vec<String> = self.call("GetCapabilities", &()).await?.body().deserialize()?;
        let can = |name: &str| capabilities.iter().any(|known| known == name);
        let message = {
            let shown = self.shown.borrow();
            let Some(Shown { note, id: None }) = shown.get(&key) else { return Ok(None) };
            let body = if can("body-markup") { escape(&note.body) } else { note.body.clone() };
            let mut actions = Vec::new();
            if can("actions") {
                for (key, label) in &note.buttons {
                    actions.extend([*key, *label]);
                }
            }
            let (urgency, timeout) = if note.question { (2_u8, 0_i32) } else { (1, -1) };
            let hints: HashMap<&str, Variant<'_>> =
                HashMap::from([("urgency", urgency.into()), ("desktop-entry", "hdg-share".into())]);
            // Pas d'aperçu d'une image reçue : le serveur la décoderait sans que personne l'ait demandé.
            ("hdg-share", 0_u32, note.icon, note.title.clone(), body, actions, hints, timeout)
        };
        self.call("Notify", &message).await?.body().deserialize().map(Some)
    }

    async fn call<B>(&self, method: &str, body: &B) -> zbus::Result<BusMessage>
    where
        B: serde::Serialize + zbus::DynamicType,
    {
        self.session.call_method(Some(SERVICE), PATH, Some(SERVICE), method, body).await
    }
}

/// Signaux à suivre : ceux du serveur, et son arrivée ou son départ.
pub(super) fn rules() -> zbus::Result<[MatchRule<'static>; 2]> {
    let rule = || MatchRule::builder().msg_type(Type::Signal);
    Ok([
        rule().sender(SERVICE).interface(SERVICE).build()?,
        rule().sender("org.freedesktop.DBus").member("NameOwnerChanged").arg(0, SERVICE).build()?,
    ])
}

impl Event {
    pub(super) fn read(message: &BusMessage) -> Option<Self> {
        let body = message.body();
        match message.header().member()?.as_str() {
            "ActionInvoked" => body.deserialize().ok().map(|(id, key)| Self::Pressed { id, key }),
            "NotificationClosed" => body.deserialize::<(u32, u32)>().ok().map(|(id, _)| Self::Closed { id }),
            "NameOwnerChanged" => {
                let (_, _, owner): (String, String, String) = body.deserialize().ok()?;
                Some(if owner.is_empty() { Self::Stopped } else { Self::Started })
            }
            _ => None,
        }
    }
}

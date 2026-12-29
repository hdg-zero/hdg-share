//! Service de session : reçoit, envoie, prévient, et répond à la fenêtre et à la ligne de commande.
//!
//! Tout s'exécute sur un seul fil, sauf la lecture et l'écriture des fichiers, et le presse-papiers. Aucun emprunt de
//! `RefCell` ne traverse un point d'attente. Au repos, rien n'est interrogé à intervalle régulier : le service
//! dort jusqu'à un signal du bus, une connexion ou une annonce.

mod clipboard;
mod disk;
mod inbox;
mod messages;
mod nearby;
pub(crate) mod network;
mod notify;
mod open;
mod outbox;
mod parcel;
mod server;
mod station;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    net::Ipv4Addr,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use aws_lc_rs::rand::{SecureRandom as _, SystemRandom};
use futures_util::{Stream, StreamExt as _, stream};
use sd_notify::NotifyState;
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::Notify,
    task::{LocalSet, spawn_local},
    time::{sleep, timeout},
};
use zbus::{Connection, MatchRule, Message, MessageStream};

use self::{
    inbox::Inbox,
    nearby::Nearby,
    network::Network,
    notify::{Event, Note, Notifications, Subject},
    outbox::Outbox,
    server::Clients,
    station::Station,
};
use crate::{
    ipc::Action,
    model::{self, Decision, State},
    paths,
    protocol::{
        dto::Device,
        identity::{Identity, hex},
        server::Server,
    },
    settings::Settings,
    store::{KnownNetwork, Store},
};

/// Regroupe les changements rapprochés en un seul message, imperceptible à l'œil.
const SETTLE: Duration = Duration::from_millis(60);

struct Agent {
    settings: Settings,
    identity: Identity,
    store: RefCell<Store>,
    inbox: Inbox,
    outbox: Outbox,
    /// Appareils visibles, par empreinte.
    nearby: RefCell<HashMap<String, Nearby>>,
    session: Connection,
    notifications: Notifications,
    clients: Clients,
    connected: RefCell<Vec<Network>>,
    /// Port ouvert, par clé de réseau.
    stations: RefCell<HashMap<String, Station>>,
    /// Réseaux sur lesquels la question a déjà été posée depuis le lancement.
    asked: RefCell<HashSet<String>>,
    /// Appareils auxquels on vient de se présenter.
    answered: RefCell<HashMap<Ipv4Addr, Instant>>,
    /// Pourquoi les réseaux ne sont pas connus.
    problem: RefCell<Option<String>>,
    /// Un choix de l'utilisateur change les réseaux à ouvrir.
    networks_changed: Notify,
    /// Les réseaux ont été lus au moins une fois.
    networks_read: Notify,
    changed: Notify,
}

/// Temps laissé à NetworkManager avant de se déclarer prêt sans lui.
const FIRST_READ: Duration = Duration::from_secs(3);

/// Nombre imprévisible de 128 bits.
fn random_id() -> String {
    let mut bytes = [0; 16];
    SystemRandom::new().fill(&mut bytes).expect("le noyau fournit toujours de l'aléa");
    hex(&bytes)
}

/// Date à enregistrer.
fn now() -> String {
    jiff::Timestamp::now().round(jiff::Unit::Second).unwrap_or_else(|_| jiff::Timestamp::now()).to_string()
}

pub(crate) fn run() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        // Écritures simultanées, au plus une par fichier en cours.
        .max_blocking_threads(64)
        .thread_keep_alive(Duration::from_secs(1))
        .build()?;
    let result = LocalSet::new().block_on(&runtime, serve());
    // Une écriture en cours se termine seule : son fichier incomplet disparaît avec elle.
    runtime.shutdown_timeout(Duration::from_secs(2));
    result
}

async fn serve() -> anyhow::Result<()> {
    let listener = server::listen().await?;
    let folder = paths::state()?;
    let (identity, store) = (Identity::load(&folder)?, Store::load(&folder)?);
    let session = Connection::session().await.context("connexion au bus de la session")?;
    let agent = Rc::new(Agent {
        settings: Settings::load()?,
        identity,
        store: RefCell::new(store),
        inbox: Inbox::default(),
        outbox: Outbox::default(),
        nearby: RefCell::default(),
        notifications: Notifications::new(session.clone()),
        session,
        clients: Clients::default(),
        connected: RefCell::default(),
        stations: RefCell::default(),
        asked: RefCell::default(),
        answered: RefCell::default(),
        problem: RefCell::default(),
        networks_changed: Notify::default(),
        networks_read: Notify::default(),
        changed: Notify::default(),
    });
    if let Ok(folder) = disk::Folder::open(&agent.settings.folder) {
        folder.clean();
    }
    let protocol = Server::new(Rc::new(agent.clone()), &agent.identity)?;
    let events = follow(&agent.session, &notify::rules()?).await?;
    spawn_local(agent.clone().follow_notifications(events));
    spawn_local(agent.clone().publish());
    spawn_local(agent.clone().follow_networks(protocol));
    spawn_local(server::accept(agent.clone(), listener));

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    // Une commande lancée juste après le démarrage doit trouver le réseau du moment.
    let _ = timeout(FIRST_READ, agent.networks_read.notified()).await;
    if let Err(error) = sd_notify::notify(&[NotifyState::Ready]) {
        eprintln!("systemd injoignable : {error}");
    }
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
    let _ = sd_notify::notify(&[NotifyState::Stopping]);
    server::close();
    Ok(())
}

/// Signaux du bus qui répondent à l'une des règles.
async fn follow(
    bus: &Connection,
    rules: &[MatchRule<'static>],
) -> zbus::Result<impl Stream<Item = Message> + Unpin + use<>> {
    let mut streams = Vec::new();
    for rule in rules {
        let stream = MessageStream::for_match_rule(rule.clone(), bus, None).await?;
        streams.push(stream.filter_map(|message| std::future::ready(message.ok())).boxed_local());
    }
    Ok(stream::select_all(streams))
}

impl Agent {
    /// L'état a changé : le présenter aux clients.
    fn touch(&self) {
        self.changed.notify_one();
    }

    async fn publish(self: Rc<Self>) {
        loop {
            self.changed.notified().await;
            sleep(SETTLE).await;
            if self.clients.any() {
                self.clients.publish(&self.state());
            }
        }
    }

    /// Un morceau est arrivé. Personne ne regarde, le plus souvent.
    fn progress(&self) {
        if self.clients.any() {
            self.touch();
        }
    }

    fn tell(self: &Rc<Self>, note: Note) {
        let agent = self.clone();
        spawn_local(async move {
            agent.notifications.show(note).await;
            agent.touch();
        });
    }

    fn state(&self) -> State {
        let store = self.store.borrow();
        let networks = self.network_list();
        let mut problems: Vec<String> = self.problem.borrow().iter().cloned().collect();
        if self.notifications.missing() {
            problems.push(model::NO_NOTIFICATIONS.to_owned());
        }
        State {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            name: self.settings.name.clone(),
            fingerprint: self.identity.fingerprint.clone(),
            folder: self.settings.folder.display().to_string(),
            paused: store.paused(),
            receiving: networks.iter().any(|network| network.listening),
            wayland: std::env::var_os("WAYLAND_DISPLAY").is_some(),
            networks,
            requests: self.inbox.requests(),
            transfers: [self.inbox.transfers(), self.outbox.transfers()].concat(),
            devices: store.devices().to_vec(),
            nearby: self.nearby_list(),
            sent: self.outbox.sent(),
            history: store.history().to_vec(),
            problems,
        }
    }

    /// Réseaux connectés, puis ceux dont le choix est retenu.
    fn network_list(&self) -> Vec<model::Network> {
        let (store, stations) = (self.store.borrow(), self.stations.borrow());
        let connected = self.connected.borrow();
        let mut list: Vec<model::Network> = Vec::new();
        for network in connected.iter() {
            let station = stations.get(&network.key);
            list.push(model::Network {
                key: network.key.clone(),
                name: network.name.clone(),
                wifi: network.wifi,
                open: network.open,
                allowed: store.networks().get(&network.key).map(|known| known.allowed),
                connected: true,
                interface: Some(network.interface.clone()),
                address: Some(network.address.to_string()),
                listening: station.is_some_and(|station| station.listening),
                problem: station.and_then(|station| station.problem.clone()),
                contact: station.and_then(|station| station.contact.clone()),
            });
        }
        for (key, known) in store.networks() {
            if connected.iter().all(|network| network.key != *key) {
                list.push(model::Network {
                    key: key.clone(),
                    name: known.name.clone(),
                    wifi: known.wifi,
                    open: known.open,
                    allowed: Some(known.allowed),
                    connected: false,
                    interface: None,
                    address: None,
                    listening: false,
                    problem: None,
                    contact: None,
                });
            }
        }
        list
    }

    /// Ce poste, tel qu'il se présente.
    fn presentation(&self) -> Device {
        Device::local(&self.settings.name, &self.identity.fingerprint)
    }

    /// Rend le numéro de l'envoi, si l'action en commence un.
    async fn perform(self: &Rc<Self>, action: Action) -> anyhow::Result<Option<u64>> {
        let mut transfer = None;
        match action {
            Action::Subscribe | Action::Status => {}
            Action::Pause { on } => {
                self.store.borrow_mut().set_paused(on)?;
                self.networks_changed.notify_one();
            }
            Action::Answer { request, decision } => self.inbox.answer(request, decision)?,
            Action::Forget { device } => {
                let known = self.store.borrow_mut().forget(&device)?;
                self.inbox.drop_device(&device);
                anyhow::ensure!(known, "cet appareil n'est pas approuvé");
            }
            Action::Network { key, allow } => self.choose_network(&key, allow).await?,
            Action::Open { file, folder } => {
                let path = {
                    let store = self.store.borrow();
                    let file = store.history().iter().find(|received| received.id == file);
                    file.context("ce fichier n'est plus dans l'historique")?.path.clone()
                };
                let path = Path::new(&path);
                // Un programme reçu ne se lance pas d'ici : son dossier s'ouvre à la place.
                if folder || !open::is_safe(path) {
                    open::in_folder(&self.session, path).await?;
                } else {
                    open::file(&self.session, path).await?;
                }
            }
            Action::OpenFolder => open::folder(&self.session, &self.settings.folder).await?,
            Action::Cancel { transfer } => {
                if !self.outbox.cancel(transfer) {
                    self.inbox.cancel(transfer)?;
                }
            }
            Action::ClearHistory => self.store.borrow_mut().clear_history()?,
            Action::Announce => self.announce(),
            Action::Send { device, confirmed, content } => {
                transfer = Some(self.send(&device, confirmed, content).await?);
            }
        }
        self.touch();
        Ok(transfer)
    }

    async fn choose_network(&self, key: &str, allow: Option<bool>) -> anyhow::Result<()> {
        {
            let connected = self.connected.borrow();
            let connected = connected.iter().find(|network| network.key == key).map(|network| KnownNetwork {
                name: network.name.clone(),
                wifi: network.wifi,
                open: network.open,
                allowed: false,
            });
            let mut store = self.store.borrow_mut();
            let known = connected.or_else(|| store.networks().get(key).cloned()).context("réseau inconnu")?;
            store.set_network(key, allow.map(|allowed| KnownNetwork { allowed, ..known }))?;
        }
        self.networks_changed.notify_one();
        self.notifications.close(&Subject::Network(key.to_owned())).await;
        Ok(())
    }

    async fn follow_notifications(self: Rc<Self>, mut events: impl Stream<Item = Message> + Unpin) {
        while let Some(message) = events.next().await {
            match Event::read(&message) {
                Some(Event::Pressed { id, key }) => {
                    let Some(subject) = self.notifications.take(id) else { continue };
                    let agent = self.clone();
                    spawn_local(async move {
                        if let Err(error) = agent.press(subject, &key).await {
                            agent.tell(messages::failed(&format!("{error:#}")));
                        }
                    });
                }
                // Fermer une notification n'est pas répondre : la demande attend encore dans la fenêtre.
                Some(Event::Closed { id }) => drop(self.notifications.take(id)),
                Some(Event::Started) => {
                    let agent = self.clone();
                    spawn_local(async move { agent.notifications.started().await });
                }
                Some(Event::Stopped) | None => {}
            }
        }
    }

    async fn press(self: &Rc<Self>, subject: Subject, key: &str) -> anyhow::Result<()> {
        match (subject, key) {
            (Subject::Request(id), "accept" | "approve" | "refuse") => {
                let decision = match key {
                    "accept" => Decision::Accept,
                    "approve" => Decision::Approve,
                    _ => Decision::Refuse,
                };
                self.perform(Action::Answer { request: Some(id), decision }).await.map(drop)
            }
            (Subject::File(path), "default") => open::file(&self.session, &path).await,
            (Subject::File(path), "folder") | (Subject::Files(path), "default") => {
                open::in_folder(&self.session, &path).await
            }
            (Subject::Link(link), "default") => open::link(&self.session, &link).await,
            (Subject::Network(network), "allow" | "deny") => {
                self.perform(Action::Network { key: network, allow: Some(key == "allow") }).await.map(drop)
            }
            _ => Ok(()),
        }
    }
}

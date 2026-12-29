//! Port ouvert sur chaque réseau que l'utilisateur a choisi. Rien n'écoute sur les autres.

use std::{
    cell::Cell,
    io,
    net::{Ipv4Addr, SocketAddrV4},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures_util::{FutureExt as _, StreamExt as _};
use tokio::{
    sync::{Notify, Semaphore},
    task::spawn_local,
    time::sleep,
};
use tokio_util::sync::CancellationToken;
use zbus::Connection;

use super::{
    Agent, follow, messages,
    network::{self, Network},
    notify::Subject,
    now,
};
use crate::protocol::{
    client::{self, Target},
    discovery::Discovery,
    dto::Device,
    server::{Server, listen},
};

/// Une connexion change plusieurs fois d'état en s'établissant.
const SETTLE: Duration = Duration::from_millis(300);
/// Un téléphone répète son annonce plusieurs fois.
const REPEATED: Duration = Duration::from_secs(3);
/// Présentations simultanées.
const MAX_ANSWERS: usize = 8;
/// Nouvel essai quand un autre programme tient le port.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Station {
    interface: String,
    /// Le port est ouvert.
    pub(super) listening: bool,
    pub(super) problem: Option<String>,
    /// Date du dernier contact avec un appareil.
    pub(super) contact: Option<String>,
    /// Ferme le port, mais laisse finir les envois en cours.
    pub(super) listener: CancellationToken,
    /// Coupe aussi les connexions.
    connections: CancellationToken,
    announce: Rc<Notify>,
    /// Une recherche est en cours.
    pub(super) searching: Rc<Cell<bool>>,
    /// Date du dernier parcours de toutes les adresses.
    pub(super) swept: Option<Instant>,
}

impl Drop for Station {
    fn drop(&mut self) {
        self.listener.cancel();
        self.connections.cancel();
    }
}

type Protocol = Rc<Server<Rc<Agent>>>;

impl Agent {
    /// Suit les réseaux, sans fin.
    pub(super) async fn follow_networks(self: Rc<Self>, protocol: Protocol) {
        loop {
            if let Err(error) = self.watch(&protocol).await {
                eprintln!("bus système : {error}");
            }
            self.set_networks(Err("Le bus système ne répond pas.".to_owned()), &protocol);
            sleep(RETRY).await;
        }
    }

    async fn watch(self: &Rc<Self>, protocol: &Protocol) -> zbus::Result<()> {
        let system = Connection::system().await?;
        let mut signals = follow(&system, &network::rules()?).await?;
        loop {
            let networks = network::connected(&system).await.map_err(|error| {
                eprintln!("NetworkManager : {error}");
                "NetworkManager ne répond pas : aucun réseau n'est connu.".to_owned()
            });
            self.set_networks(networks, protocol);
            self.networks_read.notify_one();
            let blocked = self.stations.borrow().values().any(|station| station.problem.is_some());
            let mut woken = false;
            tokio::select! {
                signal = signals.next() => {
                    let Some(mut signal) = signal else { return Ok(()) };
                    sleep(SETTLE).await;
                    loop {
                        let name = signal.header().member().map(|member| member.as_str() == "PrepareForSleep");
                        woken |= name == Some(true) && signal.body().deserialize() == Ok(false);
                        match signals.next().now_or_never() {
                            Some(Some(next)) => signal = next,
                            Some(None) => return Ok(()),
                            None => break,
                        }
                    }
                }
                () = self.networks_changed.notified() => {}
                () = sleep(RETRY), if blocked => {}
            }
            if woken {
                self.announce();
            }
        }
    }

    /// Ouvre et ferme les ports selon les réseaux connectés, les choix retenus et la pause.
    fn set_networks(self: &Rc<Self>, networks: Result<Vec<Network>, String>, protocol: &Protocol) {
        self.problem.replace(networks.as_ref().err().cloned());
        let networks = networks.unwrap_or_default();
        let paused = self.store.borrow().paused();
        let allowed = |network: &Network| Some(self.store.borrow().networks().get(&network.key)?.allowed);
        self.stations.borrow_mut().retain(|key, station| {
            networks.iter().any(|network| {
                network.key == *key
                    && network.interface == station.interface
                    && allowed(network) == Some(true)
            })
        });
        self.lose_devices(paused);
        for network in &networks {
            match allowed(network) {
                Some(true) => {
                    let mut stations = self.stations.borrow_mut();
                    let station = stations.entry(network.key.clone()).or_default();
                    station.interface.clone_from(&network.interface);
                    if paused {
                        station.listener.cancel();
                        station.listening = false;
                        station.problem = None;
                    } else if !station.listening {
                        self.open(station, network, protocol);
                    }
                }
                Some(false) => {}
                // Un Wi-Fi ouvert n'est jamais proposé : le choisir demande une démarche.
                None if network.open || paused => {}
                None => {
                    if self.asked.borrow_mut().insert(network.key.clone()) {
                        self.tell(messages::network(network));
                    }
                }
            }
        }
        let gone = self.connected.replace(networks);
        for network in gone {
            if self.connected.borrow().iter().all(|other| other.key != network.key) {
                let agent = self.clone();
                spawn_local(async move { agent.notifications.close(&Subject::Network(network.key)).await });
            }
        }
        self.touch();
    }

    fn open(self: &Rc<Self>, station: &mut Station, network: &Network, protocol: &Protocol) {
        let listener = match listen(&network.interface) {
            Ok(listener) => listener,
            Err(error) => {
                let taken = error.kind() == io::ErrorKind::AddrInUse;
                let problem = if taken {
                    "Le port 53317 (TCP) est déjà utilisé par un autre programme.".to_owned()
                } else {
                    format!("Le port 53317 (TCP) ne s'ouvre pas : {error}.")
                };
                if station.problem.is_none() && taken {
                    self.tell(messages::port_taken(&network.name));
                }
                station.problem = Some(problem);
                return;
            }
        };
        station.listening = true;
        station.listener = CancellationToken::new();
        let closed = station.listener.clone();
        let run = protocol.clone().run(listener, station.connections.clone());
        spawn_local(async move {
            tokio::select! {
                () = closed.cancelled() => {}
                () = run => {}
            }
        });
        match Discovery::bind(&network.interface) {
            Ok(discovery) => {
                station.problem = None;
                let discover =
                    self.clone().discover(network.clone(), Rc::new(discovery), station.announce.clone());
                let closed = station.listener.clone();
                spawn_local(async move {
                    tokio::select! {
                        () = closed.cancelled() => {}
                        () = discover => {}
                    }
                });
            }
            Err(error) => {
                eprintln!("découverte sur {} : {error}", network.interface);
                station.problem = Some(format!("La découverte (port 53317, UDP) est impossible : {error}."));
            }
        }
    }

    /// Se présente aux appareils du réseau, et répond à ceux qui s'annoncent.
    async fn discover(self: Rc<Self>, network: Network, discovery: Rc<Discovery>, announce: Rc<Notify>) {
        let device = self.presentation();
        let announcing = async {
            loop {
                discovery.announce(&device).await;
                announce.notified().await;
            }
        };
        let places = Arc::new(Semaphore::new(MAX_ANSWERS));
        let answering = async {
            loop {
                let (ip, message) = match discovery.next().await {
                    Ok(received) => received,
                    Err(error) => {
                        // L'interface disparaît : NetworkManager le dira aussi.
                        eprintln!("découverte sur {} : {error}", network.interface);
                        sleep(REPEATED).await;
                        continue;
                    }
                };
                if message.device.fingerprint == self.identity.fingerprint
                    || !self.should_greet(&network, ip, &message.device)
                {
                    continue;
                }
                let Ok(place) = places.clone().try_acquire_owned() else { continue };
                let (agent, discovery, device) = (self.clone(), discovery.clone(), device.clone());
                let network = network.clone();
                spawn_local(async move {
                    let _place = place;
                    // Une réponse à notre annonce n'en appelle pas d'autre.
                    if !agent.greet(&network, ip, &message.device).await && message.announce {
                        let _ = discovery.answer(&device).await;
                    }
                });
            }
        };
        tokio::join!(announcing, answering);
    }

    /// Faut-il se présenter à cet appareil ? Il répète son annonce, et peut répondre par deux voies à la fois.
    pub(super) fn should_greet(&self, network: &Network, ip: Ipv4Addr, device: &Device) -> bool {
        if !network.contains(ip) {
            return false;
        }
        let mut answered = self.answered.borrow_mut();
        answered.retain(|_, date| date.elapsed() < REPEATED);
        // Jamais en clair : avec un appareil réglé sans chiffrement, rien ne s'échange.
        device.protocol == "https" && device.port != 0 && answered.insert(ip, Instant::now()).is_none()
    }

    /// Se présente à un appareil. `true` s'il a répondu, et prouvé qu'il a le certificat annoncé.
    pub(super) async fn greet(&self, network: &Network, ip: Ipv4Addr, device: &Device) -> bool {
        let target = Target {
            interface: network.interface.clone(),
            address: SocketAddrV4::new(ip, device.port),
            fingerprint: device.fingerprint.clone(),
        };
        let greeted = client::register(&self.identity, &self.presentation(), &target).await.is_ok();
        if greeted {
            self.contacted(ip);
            self.met(ip, device);
        }
        greeted
    }

    /// Un appareil du réseau nous a atteints, ou nous l'avons atteint.
    pub(super) fn contacted(&self, ip: Ipv4Addr) {
        let connected = self.connected.borrow();
        let mut stations = self.stations.borrow_mut();
        let network = connected.iter().find(|network| network.contains(ip));
        if let Some(station) = network.and_then(|network| stations.get_mut(&network.key)) {
            station.contact = Some(now());
            self.touch();
        }
    }

    /// Réseau choisi où se trouve une adresse.
    pub(super) fn network_of(&self, ip: Ipv4Addr) -> Option<Network> {
        let (connected, stations) = (self.connected.borrow(), self.stations.borrow());
        connected.iter().find(|network| network.contains(ip) && stations.contains_key(&network.key)).cloned()
    }

    /// Coupé quand le réseau est quitté ou n'est plus choisi.
    pub(super) fn leaving(&self, key: &str) -> Option<CancellationToken> {
        self.stations.borrow().get(key).map(|station| station.connections.clone())
    }

    /// Se présente à nouveau sur tous les réseaux ouverts. Les appareils encore là répondent aussitôt.
    pub(super) fn announce(&self) {
        for station in self.stations.borrow().values() {
            station.announce.notify_one();
        }
    }
}

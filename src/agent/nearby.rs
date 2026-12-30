//! Appareils visibles, à qui l'on peut envoyer. Chacun a prouvé qu'il détient le certificat qu'il annonce. Rien
//! ne les surveille : une recherche retrouve ceux qui sont là, et écarte ceux qui se taisent.
//!
//! L'annonce ne suffit pas à trouver un téléphone : beaucoup de bornes Wi-Fi et d'économies d'énergie retiennent la
//! multidiffusion. Une recherche frappe donc aussi aux adresses connues, puis à toutes celles du réseau, comme
//! LocalSend.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures_util::{StreamExt as _, stream};
use tokio::task::spawn_local;
use tokio_util::sync::CancellationToken;

use super::{Agent, messages, network::Network};
use crate::{
    model,
    protocol::{
        PORT,
        client::{self, Target},
        dto::Device,
    },
    text,
};

/// Au-delà, un appareil dont on n'a pas de nouvelles est oublié à la recherche suivante, sauf s'il y répond.
const SILENT: Duration = Duration::from_secs(30);
/// Tant que quelqu'un répond, délai entre deux parcours de toutes les adresses d'un réseau.
const SWEEP: Duration = Duration::from_secs(60);
/// Adresses essayées à la fois.
const MAX_KNOCKS: usize = 128;
/// Un inconnu ne peut pas remplir la liste au point d'en chasser les autres.
const MAX_DEVICES: usize = 64;

pub(super) struct Nearby {
    name: String,
    model: Option<String>,
    kind: Option<String>,
    address: SocketAddrV4,
    /// Clé du réseau.
    network: String,
    seen: Instant,
}

/// Appareil joignable, et ce qui coupe l'envoi si son réseau disparaît.
pub(super) struct Reachable {
    pub(super) name: String,
    pub(super) approved: bool,
    pub(super) target: Target,
    pub(super) leaving: CancellationToken,
}

impl Agent {
    /// Un appareil vient de prouver son identité.
    pub(super) fn met(&self, ip: Ipv4Addr, device: &Device) {
        let fingerprint = device.fingerprint.to_uppercase();
        let Some(network) = self.network_of(ip) else { return };
        if device.protocol != "https" || device.port == 0 || fingerprint == self.identity.fingerprint {
            return;
        }
        let approved = self.store.borrow().device(&fingerprint).is_some();
        let mut nearby = self.nearby.borrow_mut();
        if !approved && nearby.len() >= MAX_DEVICES && !nearby.contains_key(&fingerprint) {
            return;
        }
        let short = |text: &Option<String>| text.as_deref().map(|text| text::clean(text, text::MAX_NAME));
        nearby.insert(
            fingerprint,
            Nearby {
                name: text::device_name(&device.alias),
                model: short(&device.device_model),
                kind: short(&device.device_type),
                address: SocketAddrV4::new(ip, device.port),
                network: network.key,
                seen: Instant::now(),
            },
        );
        self.touch();
    }

    /// Cherche les appareils des réseaux ouverts, une recherche à la fois sur chacun. Seulement à la demande de
    /// l'utilisateur : le service au repos ne cherche personne.
    pub(super) fn search(self: &Rc<Self>) {
        self.announce();
        for network in self.connected.borrow().iter() {
            let stations = self.stations.borrow();
            let Some(station) = stations.get(&network.key).filter(|station| station.listening) else {
                continue;
            };
            let (searching, closed) = (station.searching.clone(), station.listener.clone());
            if searching.replace(true) {
                continue;
            }
            let known: Vec<_> = self.nearby.borrow().values().map(|device| device.address).collect();
            let (agent, network) = (self.clone(), network.clone());
            spawn_local(async move {
                tokio::select! {
                    () = closed.cancelled() => {}
                    () = agent.look_around(&network, known) => {}
                }
                searching.set(false);
            });
        }
        // Leur adresse vient d'être retenue : ceux qui sont encore là reviennent aussitôt.
        self.nearby.borrow_mut().retain(|_, device| device.seen.elapsed() < SILENT);
        self.touch();
    }

    /// D'abord aux adresses connues. Si personne n'y répond, ou de temps en temps, à toutes celles du réseau.
    async fn look_around(&self, network: &Network, known: Vec<SocketAddrV4>) {
        let start = Instant::now();
        self.knock(network, known.into_iter().filter(|address| network.contains(*address.ip()))).await;
        let answered: Vec<_> = {
            let nearby = self.nearby.borrow();
            let seen = nearby.values().filter(|device| device.network == network.key && device.seen >= start);
            seen.map(|device| *device.address.ip()).collect()
        };
        {
            let mut stations = self.stations.borrow_mut();
            let Some(station) = stations.get_mut(&network.key) else { return };
            if !answered.is_empty() && station.swept.is_some_and(|date| date.elapsed() < SWEEP) {
                return;
            }
            station.swept = Some(start);
        }
        let others = network.neighbours().filter(|ip| !answered.contains(ip));
        self.knock(network, others.map(|ip| SocketAddrV4::new(ip, PORT))).await;
    }

    /// Se présente à chaque adresse, et retient les appareils qui répondent.
    async fn knock(&self, network: &Network, addresses: impl IntoIterator<Item = SocketAddrV4>) {
        let local = self.presentation();
        stream::iter(addresses)
            .for_each_concurrent(MAX_KNOCKS, async |address| {
                let found = client::find(&self.identity, &local, &network.interface, address).await;
                if let Ok(device) = found
                    && device.fingerprint != self.identity.fingerprint
                {
                    self.contacted(*address.ip());
                    self.met(*address.ip(), &device);
                }
            })
            .await;
    }

    /// Oublie les appareils d'un réseau quitté, ou tous : en pause, ce poste ne cherche plus personne.
    pub(super) fn lose_devices(&self, all: bool) {
        let stations = self.stations.borrow();
        self.nearby.borrow_mut().retain(|_, device| !all && stations.contains_key(&device.network));
    }

    /// Un appareil qui ne répond plus.
    pub(super) fn lose_device(&self, fingerprint: &str) {
        self.nearby.borrow_mut().remove(fingerprint);
        self.touch();
    }

    /// Les approuvés d'abord, puis par nom.
    pub(super) fn nearby_list(&self) -> Vec<model::Nearby> {
        let store = self.store.borrow();
        let mut list: Vec<_> = self
            .nearby
            .borrow()
            .iter()
            .map(|(fingerprint, device)| {
                let approved = store.device(fingerprint).is_some();
                let same = |known: &model::Device| messages::same_name(&known.name, &device.name);
                model::Nearby {
                    fingerprint: fingerprint.clone(),
                    name: device.name.clone(),
                    model: device.model.clone(),
                    kind: device.kind.clone(),
                    address: device.address.ip().to_string(),
                    approved,
                    impostor: !approved && store.devices().iter().any(same),
                }
            })
            .collect();
        list.sort_unstable_by_key(|device| {
            (!device.approved, device.name.to_lowercase(), device.fingerprint.clone())
        });
        list
    }

    pub(super) fn reach(&self, fingerprint: &str) -> anyhow::Result<Reachable> {
        let nearby = self.nearby.borrow();
        let device = nearby.get(fingerprint).context("cet appareil n'est plus visible")?;
        let connected = self.connected.borrow();
        let network = connected.iter().find(|network| network.key == device.network);
        let leaving = self.leaving(&device.network);
        let (network, leaving) = network.zip(leaving).context("cet appareil n'est plus visible")?;
        Ok(Reachable {
            name: device.name.clone(),
            approved: self.store.borrow().device(fingerprint).is_some(),
            target: Target {
                interface: network.interface.clone(),
                address: device.address,
                fingerprint: fingerprint.to_owned(),
            },
            leaving,
        })
    }
}

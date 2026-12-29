//! Appareils visibles, à qui l'on peut envoyer. Chacun a prouvé qu'il détient le certificat qu'il annonce. Rien
//! ne les surveille : une recherche écarte ceux qui se taisent.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, Instant},
};

use anyhow::Context as _;
use tokio_util::sync::CancellationToken;

use super::{Agent, messages};
use crate::{
    model,
    protocol::{client::Target, dto::Device},
    text,
};

/// Au-delà, un appareil dont on n'a pas de nouvelles est oublié à la recherche suivante.
const SILENT: Duration = Duration::from_secs(30);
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

    pub(super) fn forget_silent(&self) {
        self.nearby.borrow_mut().retain(|_, device| device.seen.elapsed() < SILENT);
        self.touch();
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

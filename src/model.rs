//! État de hdg-share, tel que le service le publie et que la fenêtre, la ligne de commande et les scripts le
//! lisent. Les textes venus de l'extérieur y sont déjà nettoyés.

use serde::{Deserialize, Serialize};

/// Les demandes ne se voient alors que dans la fenêtre.
pub(crate) const NO_NOTIFICATIONS: &str = "Aucun serveur de notifications ne répond.";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct State {
    pub version: String,
    /// Nom sous lequel ce poste apparaît sur le téléphone.
    pub name: String,
    pub fingerprint: String,
    /// Dossier de réception.
    pub folder: String,
    pub paused: bool,
    /// Un téléphone peut envoyer en ce moment.
    pub receiving: bool,
    /// Le service connaît l'écran, dont dépend le presse-papiers.
    pub wayland: bool,
    pub networks: Vec<Network>,
    pub requests: Vec<Request>,
    pub transfers: Vec<Transfer>,
    pub devices: Vec<Device>,
    /// Appareils visibles, à qui l'on peut envoyer.
    #[serde(default)]
    pub nearby: Vec<Nearby>,
    /// Bilan des derniers envois depuis ce poste, du plus récent au plus ancien, oublié à l'arrêt du service.
    #[serde(default)]
    pub sent: Vec<Sent>,
    /// Derniers fichiers reçus, du plus récent au plus ancien. Un texte n'y est jamais.
    pub history: Vec<Received>,
    /// Ce qui empêche une partie du fonctionnement, en une phrase chacun.
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Network {
    pub key: String,
    pub name: String,
    pub wifi: bool,
    /// Wi-Fi sans mot de passe : n'importe qui peut en créer un du même nom.
    pub open: bool,
    /// `None` tant que la question n'a pas de réponse. Rien n'est reçu en attendant.
    pub allowed: Option<bool>,
    pub connected: bool,
    pub interface: Option<String>,
    pub address: Option<String>,
    /// Le port est ouvert sur ce réseau.
    pub listening: bool,
    pub problem: Option<String>,
    /// Date du dernier contact avec un appareil depuis la connexion.
    pub contact: Option<String>,
}

/// Envoi qui attend une réponse.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    pub id: u64,
    pub name: String,
    pub fingerprint: String,
    pub address: String,
    /// « 3 fichiers, 12 Mio », ou « un texte ».
    pub summary: String,
    pub files: Vec<String>,
    /// Un appareil approuvé porte déjà ce nom, avec un autre certificat.
    pub impostor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Decision {
    /// Cet envoi seulement.
    Accept,
    /// Cet envoi et les suivants.
    Approve,
    Refuse,
}

/// Appareil visible, dont le certificat a été vérifié.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Nearby {
    pub fingerprint: String,
    pub name: String,
    pub model: Option<String>,
    /// « mobile », « desktop »…
    pub kind: Option<String>,
    pub address: String,
    pub approved: bool,
    /// Un appareil approuvé porte déjà ce nom, avec un autre certificat.
    pub impostor: bool,
}

/// Envoi terminé, depuis ce poste.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Sent {
    pub id: u64,
    pub device: String,
    /// « photo.jpg », « 3 fichiers » ou « un texte ». Jamais le texte lui-même.
    pub summary: String,
    pub files: usize,
    pub files_done: usize,
    pub size: u64,
    pub date: String,
    /// Pourquoi tout n'est pas arrivé.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Transfer {
    pub id: u64,
    /// Depuis ce poste, et non vers lui.
    #[serde(default)]
    pub outgoing: bool,
    /// L'autre appareil n'a pas encore accepté.
    #[serde(default)]
    pub waiting: bool,
    pub device: String,
    /// Fichier en cours.
    pub file: String,
    pub files: usize,
    pub files_done: usize,
    pub size: u64,
    pub done: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Device {
    pub fingerprint: String,
    pub name: String,
    pub approved: String,
    /// Dernier envoi.
    pub last: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Received {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub device: String,
    pub date: String,
}

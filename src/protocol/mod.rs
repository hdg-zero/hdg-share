//! Protocole LocalSend 2.2, sans rien du bureau : <https://github.com/localsend/protocol>.
//!
//! Le serveur transmet ses demandes à un `Receiver`. Le client, qui annonce ce poste, est aussi le point de
//! départ d'un futur envoi : il s'identifie avec le même certificat et vérifie celui de l'autre.

pub(crate) mod client;
pub(crate) mod discovery;
pub(crate) mod dto;
pub(crate) mod identity;
pub(crate) mod server;
mod tls;

use std::net::Ipv4Addr;

pub(crate) const PORT: u16 = 53317;
pub(crate) const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
pub(crate) const VERSION: &str = "2.1";

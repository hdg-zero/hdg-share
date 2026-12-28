//! Découverte par multidiffusion. Une socket par réseau choisi, attachée à son interface : le noyau écarte
//! ce qui vient d'ailleurs, et rien n'est annoncé ailleurs.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use rustix::net::netdevice::name_to_index;
use socket2::{Domain, InterfaceIndexOrAddress, Protocol, Socket, Type};
use tokio::{net::UdpSocket, time::sleep};

use super::{
    GROUP, PORT,
    dto::{Announcement, Device},
};

/// Un datagramme se perd facilement, surtout juste après la connexion au Wi-Fi.
const REPEATS: [Duration; 3] =
    [Duration::from_millis(100), Duration::from_millis(500), Duration::from_secs(2)];

pub(crate) struct Discovery(UdpSocket);

impl Discovery {
    pub(crate) fn bind(interface: &str) -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        // Le port de découverte se partage entre applications LocalSend.
        socket.set_reuse_address(true)?;
        socket.bind_device(Some(interface.as_bytes()))?;
        socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())?;
        let index = InterfaceIndexOrAddress::Index(name_to_index(&socket, interface)?);
        socket.join_multicast_v4_n(&GROUP, &index)?;
        socket.set_multicast_ttl_v4(1)?;
        // Nos propres annonces ne reviennent pas nous réveiller.
        socket.set_multicast_loop_v4(false)?;
        socket.set_nonblocking(true)?;
        Ok(Self(UdpSocket::from_std(socket.into())?))
    }

    async fn send(&self, device: &Device, announce: bool) -> io::Result<()> {
        let message = serde_json::to_vec(&Announcement { device: device.clone(), announce })?;
        self.0.send_to(&message, (GROUP, PORT)).await.map(drop)
    }

    /// Demande à tous les appareils du réseau de se présenter.
    pub(crate) async fn announce(&self, device: &Device) {
        for delay in REPEATS {
            sleep(delay).await;
            if let Err(error) = self.send(device, true).await {
                eprintln!("annonce impossible : {error}");
            }
        }
    }

    /// Réponse de secours, pour un appareil que l'on ne peut pas joindre en HTTPS.
    pub(crate) async fn answer(&self, device: &Device) -> io::Result<()> {
        self.send(device, false).await
    }

    /// Prochaine annonce lisible, et l'adresse de son auteur.
    pub(crate) async fn next(&self) -> io::Result<(Ipv4Addr, Announcement)> {
        let mut buffer = [0; 4096];
        loop {
            let (size, source) = self.0.recv_from(&mut buffer).await?;
            if let (IpAddr::V4(ip), Ok(message)) =
                (SocketAddr::ip(&source), serde_json::from_slice(&buffer[..size]))
            {
                return Ok((ip, message));
            }
        }
    }
}

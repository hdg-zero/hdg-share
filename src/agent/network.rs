//! Réseaux connectés, lus auprès de NetworkManager.
//!
//! Un Wi-Fi est reconnu par son profil, donc par son mot de passe et non
//! par son nom. Un réseau filaire l'est par l'adresse matérielle de sa passerelle : un même profil sert à tous.

use std::{collections::HashMap, fs, net::Ipv4Addr, time::Duration};

use tokio::{net::UdpSocket, time::sleep};
use zbus::{Connection, MatchRule, OwnedObjectPath, OwnedVariant, message::Type};

const SERVICE: &str = "org.freedesktop.NetworkManager";

/// Réseau connecté.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Network {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) wifi: bool,
    pub(super) open: bool,
    pub(super) interface: String,
    pub(super) address: Ipv4Addr,
    pub(super) prefix: u8,
}

impl Network {
    pub(super) fn contains(&self, ip: Ipv4Addr) -> bool {
        let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix.min(32))).unwrap_or(0);
        ip.to_bits() & mask == self.address.to_bits() & mask
    }

    /// Les autres adresses du réseau, ou les 254 les plus proches s'il est plus grand.
    pub(super) fn neighbours(&self) -> impl Iterator<Item = Ipv4Addr> + use<> {
        let own = self.address.to_bits();
        let hosts = u32::MAX.checked_shr(u32::from(self.prefix.max(24))).unwrap_or(0);
        ((own & !hosts) + 1..own | hosts).filter(move |ip| *ip != own).map(Ipv4Addr::from_bits)
    }
}

type Properties = HashMap<String, OwnedVariant>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn get<T: TryFrom<OwnedVariant>>(properties: &Properties, name: &str) -> Option<T> {
    T::try_from(properties.get(name)?.clone()).ok()
}

/// Signaux qui annoncent un changement de réseau. La force du signal Wi-Fi, qui change sans cesse, est
/// écartée par le bus : elle ne réveille pas le service.
pub(super) fn rules() -> zbus::Result<Vec<MatchRule<'static>>> {
    let rule = || MatchRule::builder().msg_type(Type::Signal);
    let mut rules = vec![
        rule().sender("org.freedesktop.DBus").member("NameOwnerChanged").arg(0, SERVICE).build()?,
        // Réveil après une mise en veille : un réseau filaire a pu rester connecté.
        rule().interface("org.freedesktop.login1.Manager").member("PrepareForSleep").build()?,
    ];
    for interface in ["", ".Connection.Active", ".IP4Config"] {
        let changed =
            rule().sender(SERVICE).member("PropertiesChanged").arg(0, format!("{SERVICE}{interface}"));
        rules.push(changed.build()?);
    }
    Ok(rules)
}

/// Réseaux connectés en ce moment.
pub(super) async fn connected(system: &Connection) -> zbus::Result<Vec<Network>> {
    let reply = system
        .call_method(
            Some(SERVICE),
            "/org/freedesktop",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let mut networks: Vec<Network> = Vec::new();
    for (mut network, gateway) in read(&reply.body().deserialize()?) {
        if !network.wifi
            && let Some(gateway) = gateway
            && let Some(hardware) = hardware_address(gateway, &network.interface).await
        {
            network.key = format!("{}@{hardware}", network.key);
        }
        networks.push(network);
    }
    networks.sort_by(|a, b| (&a.name, &a.interface).cmp(&(&b.name, &b.interface)));
    Ok(networks)
}

/// Réseaux locaux parmi les objets de NetworkManager, avec leur passerelle. Les tunnels, dont ceux d'un VPN,
/// et les interfaces gérées par un autre programme n'en sont pas.
fn read(objects: &Objects) -> Vec<(Network, Option<Ipv4Addr>)> {
    let find =
        |path: &OwnedObjectPath, interface: &str| objects.get(path)?.get(&format!("{SERVICE}.{interface}"));
    let read = |active: &Properties| {
        const ACTIVATED: u32 = 2;
        const EXTERNAL: u32 = 0x80;
        let kind: String = get(active, "Type")?;
        let wifi = kind == "802-11-wireless";
        let local = wifi || matches!(kind.as_str(), "802-3-ethernet" | "bond" | "bridge" | "team" | "vlan");
        let flags: u32 = get(active, "StateFlags").unwrap_or_default();
        if !local || get::<u32>(active, "State")? != ACTIVATED || flags & EXTERNAL != 0 {
            return None;
        }
        let devices: Vec<OwnedObjectPath> = get(active, "Devices")?;
        let device = find(devices.first()?, "Device")?;
        let config = find(&get(active, "Ip4Config")?, "IP4Config")?;
        let addresses: Vec<HashMap<String, OwnedVariant>> = get(config, "AddressData")?;
        let address = addresses.first()?;
        let open = wifi && {
            let point = get::<OwnedObjectPath>(active, "SpecificObject");
            point.and_then(|path| find(&path, "AccessPoint")).is_none_or(is_open)
        };
        let gateway: Option<String> = get(config, "Gateway");
        let network = Network {
            key: get(active, "Uuid")?,
            name: crate::text::clean(&get::<String>(active, "Id")?, 64),
            wifi,
            open,
            interface: get::<String>(device, "IpInterface")
                .filter(|name| !name.is_empty())
                .or_else(|| get(device, "Interface"))?,
            address: get::<String>(address, "address")?.parse().ok()?,
            prefix: get::<u32>(address, "prefix")?.try_into().ok()?,
        };
        Some((network, gateway.and_then(|gateway| gateway.parse().ok())))
    };
    objects
        .values()
        .filter_map(|interfaces| interfaces.get(&format!("{SERVICE}.Connection.Active")).and_then(read))
        .collect()
}

/// Sans clé, ou avec une clé qui ne prouve rien (OWE, WEP) : ce peut être n'importe quel réseau de ce nom.
fn is_open(point: &Properties) -> bool {
    /// Clé partagée, 802.1X, SAE et suite B, parmi les drapeaux `NM80211ApSecurityFlags`.
    const AUTHENTICATED: u32 = 0x100 | 0x200 | 0x400 | 0x2000;
    let get = |name| get::<u32>(point, name).unwrap_or_default();
    (get("WpaFlags") | get("RsnFlags")) & AUTHENTICATED == 0
}

/// Adresse matérielle de la passerelle, lue dans la table du noyau.
async fn hardware_address(gateway: Ipv4Addr, interface: &str) -> Option<String> {
    for attempt in 0..5 {
        let table = fs::read_to_string("/proc/net/arp").ok()?;
        if let Some(address) = find_neighbour(&table, gateway, interface) {
            return Some(address);
        }
        if attempt == 0 {
            // Un datagramme sans contenu, vers le port « discard », suffit à faire chercher l'adresse.
            let poke =
                async { UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?.send_to(&[], (gateway, 9)).await };
            let _ = poke.await;
        }
        sleep(Duration::from_millis(200)).await;
    }
    None
}

/// Cherche dans `/proc/net/arp` : adresse, type, drapeaux, adresse matérielle, masque, interface.
pub(crate) fn find_neighbour(table: &str, ip: Ipv4Addr, interface: &str) -> Option<String> {
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [address, _, _, hardware, _, name] = fields[..] else { return None };
        let same = address.parse() == Ok(ip) && name == interface && hardware != "00:00:00:00:00:00";
        same.then(|| hardware.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use zbus::Variant;

    use super::*;

    fn owned(value: &Variant<'_>) -> OwnedVariant {
        value.try_to_owned().unwrap()
    }

    fn path(name: &str) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("/{name}")).unwrap()
    }

    fn object(interface: &str, properties: Vec<(&str, Variant<'_>)>) -> HashMap<String, Properties> {
        let properties =
            properties.into_iter().map(|(name, value)| (name.to_owned(), owned(&value))).collect();
        HashMap::from([(format!("{SERVICE}.{interface}"), properties)])
    }

    /// Objets de NetworkManager pour une connexion.
    fn objects(kind: &str, state: u32, flags: u32, rsn: u32) -> Objects {
        let address =
            HashMap::from([("address", Variant::from("192.168.1.20")), ("prefix", Variant::from(24_u32))]);
        HashMap::from([
            (
                path("active"),
                object(
                    "Connection.Active",
                    vec![
                        ("Type", kind.to_owned().into()),
                        ("Uuid", "u-1".into()),
                        ("Id", "Maison".into()),
                        ("State", state.into()),
                        ("StateFlags", flags.into()),
                        ("Devices", vec![path("device").into_inner()].into()),
                        ("Ip4Config", path("ip").into_inner().into()),
                        ("SpecificObject", path("point").into_inner().into()),
                    ],
                ),
            ),
            (path("device"), object("Device", vec![("Interface", "wlan0".into())])),
            (
                path("ip"),
                object(
                    "IP4Config",
                    vec![("AddressData", vec![address].into()), ("Gateway", "192.168.1.1".into())],
                ),
            ),
            (path("point"), object("AccessPoint", vec![("RsnFlags", rsn.into())])),
        ])
    }

    #[test]
    fn neighbours_are_the_other_addresses() {
        let network = |address: &str, prefix| Network {
            key: String::new(),
            name: String::new(),
            wifi: true,
            open: false,
            interface: String::new(),
            address: address.parse().unwrap(),
            prefix,
        };
        let count = |address, prefix| network(address, prefix).neighbours().count();
        let near: Vec<_> = network("192.168.1.2", 29).neighbours().map(|ip| ip.octets()[3]).collect();
        assert_eq!(near, [1, 3, 4, 5, 6]);
        assert_eq!(count("192.168.1.20", 24), 253);
        assert!(network("10.1.2.3", 8).neighbours().all(|ip| ip.octets()[..3] == [10, 1, 2]));
        assert_eq!(count("10.1.2.3", 8), 253);
        assert_eq!((count("10.0.0.1", 32), count("255.255.255.254", 24)), (0, 253));
    }

    #[test]
    fn local_networks_are_recognised() {
        const PSK: u32 = 0x188;
        let networks = read(&objects("802-11-wireless", 2, 0, PSK));
        let [(network, gateway)] = &networks[..] else { panic!("{networks:?}") };
        assert_eq!((network.key.as_str(), network.interface.as_str()), ("u-1", "wlan0"));
        assert!(network.wifi && !network.open);
        assert_eq!(*gateway, Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert!(network.contains(Ipv4Addr::new(192, 168, 1, 200)));
        assert!(!network.contains(Ipv4Addr::new(192, 168, 2, 20)));
        assert!(read(&objects("wireguard", 2, 0, 0)).is_empty());
        assert!(read(&objects("802-3-ethernet", 1, 0, 0)).is_empty());
        assert!(read(&objects("bridge", 2, 0x80, 0)).is_empty());
        assert!(read(&objects("802-11-wireless", 2, 0, 0))[0].0.open);
        // OWE chiffre, mais n'authentifie personne.
        assert!(read(&objects("802-11-wireless", 2, 0, 0x800 | 0x88))[0].0.open);
    }

    #[test]
    fn the_gateway_is_found_in_the_neighbour_table() {
        let table = "IP address       HW type     Flags       HW address            Mask     Device\n\
                     192.168.1.1      0x1         0x2         aa:bb:cc:dd:ee:ff     *        eth0\n\
                     192.168.1.2      0x1         0x0         00:00:00:00:00:00     *        eth0\n";
        let find = |last, interface| find_neighbour(table, Ipv4Addr::new(192, 168, 1, last), interface);
        assert_eq!(find(1, "eth0").as_deref(), Some("aa:bb:cc:dd:ee:ff"));
        assert_eq!(find(1, "eth1"), None);
        assert_eq!(find(2, "eth0"), None);
    }
}

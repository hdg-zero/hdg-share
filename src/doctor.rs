//! Diagnostic : ce qui empêche de recevoir, et la commande qui corrige.
//!
//! Une commande proposée ne contient jamais un nom venu de l'extérieur, qui n'a rien à faire dans une ligne à
//! copier dans un terminal.

use std::{
    env, fs, io,
    net::Ipv4Addr,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

use serde::Serialize;
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};
use wl_clipboard_rs::paste;
use zbus::Connection;

use crate::{
    agent::network::find_neighbour,
    ipc::{Action, Client},
    model::{NO_NOTIFICATIONS, Network, State},
    protocol::PORT,
    settings::Settings,
    text::size,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Verdict {
    Ok,
    Warning,
    Error,
}

#[derive(Debug, Serialize)]
pub(crate) struct Check {
    pub name: &'static str,
    pub verdict: Verdict,
    pub detail: String,
    /// Commande qui corrige.
    pub fix: Option<String>,
}

impl Check {
    fn new(name: &'static str, verdict: Verdict, detail: impl Into<String>) -> Self {
        Self { name, verdict, detail: detail.into(), fix: None }
    }

    fn ok(name: &'static str, detail: impl Into<String>) -> Self {
        Self::new(name, Verdict::Ok, detail)
    }

    fn warning(name: &'static str, detail: impl Into<String>) -> Self {
        Self::new(name, Verdict::Warning, detail)
    }

    fn error(name: &'static str, detail: impl Into<String>) -> Self {
        Self::new(name, Verdict::Error, detail)
    }

    fn fix(self, command: impl Into<String>) -> Self {
        Self { fix: Some(command.into()), ..self }
    }
}

const SERVICE: &str = "Service";
const NETWORK: &str = "Réseau";
const PORTS: &str = "Port 53317";
const FIREWALL: &str = "Pare-feu";
const MULLVAD: &str = "Mullvad";
const PHONE: &str = "Téléphone";
const FOLDER: &str = "Dossier";
const NOTIFICATIONS: &str = "Notifications";
const CLIPBOARD: &str = "Presse-papiers";
const LINKS: &str = "Liens";

/// Temps laissé aux appareils pour répondre à notre annonce.
const ANSWERS: Duration = Duration::from_secs(4);
const ALLOW_UFW: &str = "sudo ufw allow 53317 comment hdg-share";

pub(crate) async fn run(phone: Option<Ipv4Addr>) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut client = Client::connect().await.ok();
    let mut state = None;
    if let Some(client) = &mut client {
        // Les réponses arrivent pendant que le reste est vérifié.
        let _ = client.call(Action::Announce).await;
        sleep(ANSWERS).await;
        state = client.status().await.ok();
    }
    checks.push(service(state.as_ref()));
    if let Some(state) = &state {
        checks.push(networks(&state.networks));
    }
    checks.extend(port(state.as_ref(), &Port::read()));
    let contact =
        state.as_ref().is_some_and(|state| state.networks.iter().any(|network| network.contact.is_some()));
    checks.push(firewall(&Firewall::read(state.as_ref()), contact));
    checks.extend(mullvad(
        output("mullvad", &["lan", "get"]).as_deref(),
        output("mullvad", &["status"]).as_deref(),
    ));
    if let Some(state) = &state {
        let probe = match phone {
            Some(ip) => Some((ip, probe(ip, state).await)),
            None => None,
        };
        checks.extend(reach(state, probe.as_ref()));
    }
    checks.push(folder());
    checks.push(clipboard(state.as_ref()));
    checks.extend(desktop().await);
    checks
}

/// Sortie d'une commande, si elle existe et réussit. Sans traduction, pour être lue.
fn output(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new("timeout")
        .args(["3", program])
        .args(arguments)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn service(state: Option<&State>) -> Check {
    match state {
        Some(state) if state.paused => {
            Check::warning(SERVICE, "la réception est en pause").fix("hdg-share resume")
        }
        // Les notifications ont leur propre vérification.
        Some(state) => match state.problems.iter().find(|problem| *problem != NO_NOTIFICATIONS) {
            Some(problem) => Check::warning(SERVICE, problem.clone()),
            None => Check::ok(SERVICE, format!("en marche, version {}", state.version)),
        },
        None => match output("systemctl", &["--user", "is-failed", "hdg-share-agent.service"]) {
            Some(_) => Check::error(SERVICE, "arrêté après une erreur, que son journal explique")
                .fix("journalctl --user -u hdg-share-agent.service -n 20"),
            None => Check::error(SERVICE, "arrêté : aucun téléphone ne peut trouver cet ordinateur")
                .fix("systemctl --user enable --now hdg-share-agent.service"),
        },
    }
}

fn networks(networks: &[Network]) -> Check {
    let connected: Vec<&Network> = networks.iter().filter(|network| network.connected).collect();
    let names = |filter: fn(&&&Network) -> bool| {
        connected
            .iter()
            .filter(filter)
            .map(|network| format!("« {} »", network.name))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let receiving = names(|network| network.allowed == Some(true));
    if !receiving.is_empty() {
        return Check::ok(NETWORK, format!("reçoit sur {receiving}"));
    }
    // La clé vient de NetworkManager : un identifiant et une adresse matérielle, sans caractère spécial.
    let allow = |network: &Network| format!("hdg-share network allow '{}'", network.key);
    match connected[..] {
        [] => {
            Check::error(NETWORK, "l'ordinateur n'est relié à aucun réseau local").fix("nmcli device status")
        }
        [network, ..] if network.allowed == Some(false) => {
            Check::error(NETWORK, format!("vous avez choisi de ne jamais recevoir sur « {} »", network.name))
                .fix(allow(network))
        }
        [network, ..] if network.open => Check::error(
            NETWORK,
            format!(
                "« {} » n'a pas de mot de passe : n'importe qui peut s'y trouver, ou l'imiter",
                network.name
            ),
        )
        .fix(allow(network)),
        [network, ..] => Check::error(NETWORK, format!("« {} » n'est pas encore autorisé", network.name))
            .fix(allow(network)),
    }
}

/// Programme qui tient le port 53317.
#[derive(Debug, Default, PartialEq, Eq)]
struct Port {
    /// Protocole, numéro et nom du programme s'il appartient à l'utilisateur.
    owners: Vec<(&'static str, Option<(u32, String)>)>,
}

impl Port {
    fn read() -> Self {
        let mut owners = Vec::new();
        for (protocol, file) in [("TCP", "tcp"), ("UDP", "udp"), ("TCP", "tcp6"), ("UDP", "udp6")] {
            for inode in sockets(&fs::read_to_string(format!("/proc/net/{file}")).unwrap_or_default()) {
                owners.push((protocol, owner(inode)));
            }
        }
        owners.sort();
        owners.dedup();
        Self { owners }
    }
}

/// Sockets liées au port 53317, par numéro d'inode. L'état 0A est l'écoute TCP, 07 une socket UDP.
fn sockets(table: &str) -> Vec<u64> {
    let port = format!(":{PORT:04X}");
    let lines = table.lines().skip(1).map(|line| line.split_whitespace().collect::<Vec<_>>());
    lines
        .filter(|fields| fields.len() > 9 && fields[1].ends_with(&port) && matches!(fields[3], "0A" | "07"))
        .filter_map(|fields| fields[9].parse().ok())
        .collect()
}

fn owner(inode: u64) -> Option<(u32, String)> {
    let target = format!("socket:[{inode}]");
    fs::read_dir("/proc").ok()?.flatten().find_map(|process| {
        let pid = process.file_name().to_str()?.parse().ok()?;
        let mut files = fs::read_dir(process.path().join("fd")).ok()?.flatten();
        files
            .find(|file| fs::read_link(file.path()).is_ok_and(|link| link.as_os_str() == target.as_str()))?;
        let name = fs::read_to_string(process.path().join("comm")).unwrap_or_default();
        Some((pid, crate::text::clean(&name, 40)))
    })
}

fn port(state: Option<&State>, port: &Port) -> Option<Check> {
    let ours = |owner: &Option<(u32, String)>| owner.as_ref().is_some_and(|(_, name)| name == "hdg-share");
    // Le port UDP se partage entre applications LocalSend : seul un port TCP pris empêche de recevoir.
    let blocked = state.is_none_or(|state| state.networks.iter().any(|network| network.problem.is_some()));
    let other = port.owners.iter().find(|(_, owner)| !ours(owner));
    match other {
        Some((protocol, owner)) if blocked => Some(match owner {
            Some((pid, name)) => {
                Check::error(PORTS, format!("{protocol} déjà pris par « {name} »")).fix(format!("kill {pid}"))
            }
            None => {
                Check::error(PORTS, format!("{protocol} déjà pris par un programme d'un autre utilisateur"))
                    .fix("sudo ss -lptun 'sport = :53317'")
            }
        }),
        _ => {
            let problem = state?.networks.iter().find_map(|network| network.problem.clone());
            Some(match problem {
                Some(problem) => {
                    Check::error(PORTS, problem).fix("systemctl --user restart hdg-share-agent.service")
                }
                None if state?.receiving => Check::ok(PORTS, "ouvert, en TCP et en UDP"),
                None => return None,
            })
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Firewall {
    Off,
    Ufw,
    Firewalld {
        zone: String,
        open: bool,
    },
    Nftables {
        /// Le fichier de configuration filtre les entrées sans parler du port.
        blocks: bool,
    },
}

impl Firewall {
    fn read(state: Option<&State>) -> Self {
        let active = |unit: &str| output("systemctl", &["is-active", unit]).is_some();
        let ufw = fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
        if ufw.lines().any(|line| line.trim().eq_ignore_ascii_case("ENABLED=yes")) && active("ufw.service") {
            return Self::Ufw;
        }
        if active("firewalld.service") {
            let interface =
                state.and_then(|state| state.networks.iter().find_map(|network| network.interface.clone()));
            let zone = interface
                .and_then(|name| output("firewall-cmd", &[&format!("--get-zone-of-interface={name}")]))
                .or_else(|| output("firewall-cmd", &["--get-default-zone"]))
                .filter(|zone| zone.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)))
                .unwrap_or_else(|| "public".to_owned());
            let port = |protocol| {
                let query = format!("--query-port={PORT}/{protocol}");
                output("firewall-cmd", &[&format!("--zone={zone}"), &query]).is_some()
            };
            return Self::Firewalld { open: port("tcp") && port("udp"), zone };
        }
        if active("nftables.service") {
            let rules = fs::read_to_string("/etc/nftables.conf").unwrap_or_default();
            return Self::Nftables { blocks: nftables_block(&rules) };
        }
        Self::Off
    }
}

/// Un filtre d'entrée qui refuse par défaut, et ne cite pas le port.
fn nftables_block(rules: &str) -> bool {
    let rules: Vec<&str> = rules.lines().filter(|line| !line.trim_start().starts_with('#')).collect();
    let has = |text: &str| rules.iter().any(|line| line.contains(text));
    has("hook input") && has("drop") && !has(&PORT.to_string())
}

fn firewall(firewall: &Firewall, contact: bool) -> Check {
    if contact {
        return Check::ok(FIREWALL, "laisse passer : un appareil vient de joindre cet ordinateur");
    }
    match firewall {
        Firewall::Off => Check::ok(FIREWALL, "ni ufw, ni firewalld, ni nftables n'est actif"),
        // Ses règles ne sont lisibles que par root.
        Firewall::Ufw => {
            Check::warning(FIREWALL, "ufw est actif, et bloque le port 53317 sans cette règle").fix(ALLOW_UFW)
        }
        Firewall::Firewalld { open: true, zone } => {
            Check::ok(FIREWALL, format!("firewalld laisse passer le port 53317 (zone {zone})"))
        }
        Firewall::Firewalld { open: false, zone } => {
            Check::error(FIREWALL, format!("firewalld bloque le port 53317 (zone {zone})")).fix(format!(
                "sudo firewall-cmd --permanent --zone={zone} --add-port=53317/tcp --add-port=53317/udp && \
                 sudo firewall-cmd --reload"
            ))
        }
        Firewall::Nftables { blocks: true } => Check::error(
            FIREWALL,
            "/etc/nftables.conf refuse les entrées : ajoutez « meta l4proto { tcp, udp } th dport 53317 accept » à \
             sa chaîne « input », avant le refus, puis rechargez-le",
        )
        .fix("sudoedit /etc/nftables.conf && sudo systemctl reload nftables.service"),
        Firewall::Nftables { blocks: false } => Check::ok(FIREWALL, "nftables ne bloque pas le port 53317"),
    }
}

/// `lan` répond « Local network sharing setting: allow » ou « block ».
fn mullvad(lan: Option<&str>, status: Option<&str>) -> Option<Check> {
    let lan = lan?;
    if !lan.to_lowercase().contains("block") {
        return Some(Check::ok(MULLVAD, "laisse passer le réseau local"));
    }
    let off = status.is_some_and(|status| status.starts_with("Disconnected"));
    let check = if off {
        Check::warning(MULLVAD, "bloquera le réseau local dès qu'il sera connecté")
    } else {
        Check::error(MULLVAD, "bloque le réseau local")
    };
    Some(check.fix("mullvad lan set allow"))
}

#[derive(Debug, PartialEq, Eq)]
enum Probe {
    /// LocalSend a accepté la connexion.
    Open,
    /// Le téléphone répond, mais rien n'écoute.
    Closed,
    /// Le téléphone est là, sans répondre.
    Silent,
    /// Le réseau ne le connaît pas.
    Absent,
    /// Aucun réseau connecté ne contient cette adresse.
    Elsewhere,
}

async fn probe(ip: Ipv4Addr, state: &State) -> Probe {
    let result = timeout(Duration::from_secs(3), TcpStream::connect((ip, PORT))).await;
    let table = fs::read_to_string("/proc/net/arp").unwrap_or_default();
    let interfaces = || state.networks.iter().filter_map(|network| network.interface.as_deref());
    match result {
        Ok(Ok(_)) => Probe::Open,
        Ok(Err(error)) if error.kind() == io::ErrorKind::ConnectionRefused => Probe::Closed,
        _ if interfaces().any(|interface| find_neighbour(&table, ip, interface).is_some()) => Probe::Silent,
        // Une adresse du réseau est cherchée par le noyau, même sans réponse.
        _ if table.lines().any(|line| line.split_whitespace().next() == Some(&ip.to_string())) => {
            Probe::Absent
        }
        _ => Probe::Elsewhere,
    }
}

fn reach(state: &State, probe: Option<&(Ipv4Addr, Probe)>) -> Option<Check> {
    let isolated = "les deux sont-ils sur le même Wi-Fi ? Sinon, désactivez dans le routeur l'isolation des appareils \
                    (« AP isolation », « réseau invité »)";
    Some(match probe {
        Some((_, Probe::Open)) => Check::ok(PHONE, "LocalSend y répond : le réseau laisse passer"),
        Some((_, Probe::Closed)) => {
            Check::warning(PHONE, "joignable, mais LocalSend n'y est pas ouvert : ouvrez-le et recommencez")
        }
        Some((_, Probe::Silent)) => Check::warning(PHONE, "présent sur le réseau, mais muet : réveillez-le et ouvrez LocalSend"),
        Some((_, Probe::Absent)) => Check::error(PHONE, format!("invisible depuis cet ordinateur : {isolated}")),
        Some((ip, Probe::Elsewhere)) => {
            Check::error(PHONE, format!("{ip} n'appartient à aucun réseau de cet ordinateur : {isolated}"))
        }
        None if !state.receiving => return None,
        None if state.networks.iter().any(|network| network.contact.is_some()) => {
            Check::ok(PHONE, "un appareil a répondu depuis la connexion au réseau")
        }
        None => Check::warning(
            PHONE,
            "aucun appareil n'a répondu. Ouvrez LocalSend sur le téléphone et recommencez, avec son adresse IP si \
             cela persiste",
        )
        .fix("hdg-share doctor --phone IP"),
    })
}

fn folder() -> Check {
    let folder = match Settings::load() {
        Ok(settings) => settings.folder,
        Err(error) => {
            return Check::error(FOLDER, format!("{error:#}"))
                .fix("${EDITOR:-vi} ~/.config/hdg-share/config.toml");
        }
    };
    match space(&folder) {
        Ok(free) if free < 1 << 30 => {
            Check::warning(FOLDER, format!("il ne reste que {} dans {}", size(free), folder.display()))
        }
        Ok(free) => Check::ok(FOLDER, format!("{}, {} libres", folder.display(), size(free))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Check::ok(FOLDER, format!("{}, qui sera créé au premier envoi", folder.display()))
        }
        Err(error) => Check::error(FOLDER, format!("{} n'est pas utilisable : {error}", folder.display())),
    }
}

fn space(folder: &Path) -> io::Result<u64> {
    use rustix::fs::{Access, access, statvfs};
    access(folder, Access::WRITE_OK | Access::EXEC_OK)?;
    let space = statvfs(folder)?;
    Ok(space.f_bavail.saturating_mul(space.f_frsize))
}

fn clipboard(state: Option<&State>) -> Check {
    if state.is_some_and(|state| !state.wayland) {
        return Check::error(CLIPBOARD, "le service a démarré sans connaître l'écran")
            .fix("systemctl --user import-environment WAYLAND_DISPLAY && systemctl --user restart hdg-share-agent.service");
    }
    if env::var_os("WAYLAND_DISPLAY").is_none() {
        return Check::warning(
            CLIPBOARD,
            "non vérifié : cette commande est lancée hors de la session graphique",
        );
    }
    // Seuls les types proposés sont demandés, pas le contenu.
    match paste::get_mime_types(paste::ClipboardType::Regular, paste::Seat::Unspecified) {
        Ok(_) | Err(paste::Error::ClipboardEmpty | paste::Error::NoSeats) => {
            Check::ok(CLIPBOARD, "accessible")
        }
        Err(error) => Check::error(CLIPBOARD, format!("inaccessible, les textes seront refusés : {error}")),
    }
}

async fn desktop() -> Vec<Check> {
    let Ok(session) = Connection::session().await else {
        return vec![Check::error(NOTIFICATIONS, "le bus de la session ne répond pas")];
    };
    let bus = Some("org.freedesktop.DBus");
    let owned = async |name: &str| {
        let reply = session.call_method(bus, "/org/freedesktop/DBus", bus, "NameHasOwner", &name).await;
        reply.is_ok_and(|reply| reply.body().deserialize().unwrap_or(false))
    };
    // Le portail ne démarre qu'à la première demande.
    let activatable: Vec<String> =
        match session.call_method(bus, "/org/freedesktop/DBus", bus, "ListActivatableNames", &()).await {
            Ok(reply) => reply.body().deserialize().unwrap_or_default(),
            Err(_) => Vec::new(),
        };
    let notifications = if owned("org.freedesktop.Notifications").await {
        Check::ok(NOTIFICATIONS, "un serveur les affiche")
    } else {
        Check::warning(NOTIFICATIONS, "aucun serveur ne les affiche : répondez aux demandes dans la fenêtre")
            .fix("hdg-share ui")
    };
    let portal = "org.freedesktop.portal.Desktop";
    let links = if activatable.iter().any(|name| name == portal) || owned(portal).await {
        Check::ok(LINKS, "le portail du bureau peut les ouvrir")
    } else {
        Check::warning(LINKS, "le portail du bureau est absent : un lien reçu sera copié, mais pas ouvert")
            .fix("sudo pacman -S --needed xdg-desktop-portal xdg-desktop-portal-gtk")
    };
    vec![notifications, links]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(allowed: Option<bool>, connected: bool) -> Network {
        Network {
            key: "u-1".into(),
            name: "Maison; rm -rf ~".into(),
            wifi: true,
            open: false,
            allowed,
            connected,
            interface: connected.then(|| "wlan0".into()),
            address: connected.then(|| "192.168.1.2".into()),
            listening: allowed == Some(true) && connected,
            problem: None,
            contact: None,
        }
    }

    fn state(network: Network) -> State {
        State { receiving: network.listening, networks: vec![network], ..State::default() }
    }

    #[test]
    fn the_network_check_says_what_to_allow() {
        assert_eq!(networks(&[network(Some(true), true)]).verdict, Verdict::Ok);
        let check = networks(&[network(None, true)]);
        assert_eq!(check.fix.as_deref(), Some("hdg-share network allow 'u-1'"));
        assert_eq!(networks(&[network(Some(true), false)]).fix.as_deref(), Some("nmcli device status"));
    }

    #[test]
    fn the_port_owner_is_named() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
            0: 00000000:D045 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1\n\
            1: 0100007F:D045 0100007F:0016 01 00000000:00000000 00:00000000 00000000  1000        0 4243 1\n\
            2: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4244 1\n";
        assert_eq!(sockets(table), [4242]);
        let owned = |name: &str| Port { owners: vec![("TCP", Some((7, name.to_owned())))] };
        let check = port(None, &owned("localsend")).unwrap();
        assert_eq!((check.verdict, check.fix.as_deref()), (Verdict::Error, Some("kill 7")));
        assert!(port(None, &Port::default()).is_none());
        // Une autre application LocalSend partage le port UDP sans gêner.
        assert_eq!(
            port(Some(&state(network(Some(true), true))), &owned("autre")).unwrap().verdict,
            Verdict::Ok
        );
    }

    #[test]
    fn firewalls_come_with_their_command() {
        assert!(firewall(&Firewall::Ufw, false).fix.unwrap().starts_with("sudo ufw allow 53317"));
        assert_eq!(firewall(&Firewall::Ufw, true).verdict, Verdict::Ok);
        let closed = Firewall::Firewalld { zone: "home".into(), open: false };
        assert!(firewall(&closed, false).fix.unwrap().contains("--zone=home"));
        let arch = "table inet filter {\n chain input {\n type filter hook input priority filter\n policy drop\n }\n}";
        assert!(nftables_block(arch));
        assert!(!nftables_block(&arch.replace("policy drop", "udp dport 53317 accept\n policy drop")));
        assert!(!nftables_block("# hook input drop"));
    }

    #[test]
    fn mullvad_blocks_only_when_it_says_so() {
        let check = |lan: &str, status: &str| {
            mullvad(Some(&format!("Local network sharing setting: {lan}")), Some(status)).unwrap()
        };
        assert_eq!(check("allow", "Connected").verdict, Verdict::Ok);
        assert_eq!(check("block", "Connected to se-got").verdict, Verdict::Error);
        assert_eq!(check("block", "Disconnected").verdict, Verdict::Warning);
        assert!(mullvad(None, None).is_none());
    }

    #[test]
    fn isolation_is_told_from_a_sleeping_phone() {
        let state = state(network(Some(true), true));
        let ip = Ipv4Addr::new(192, 168, 1, 9);
        let verdict = |probe| reach(&state, Some(&(ip, probe))).unwrap();
        assert_eq!(verdict(Probe::Silent).verdict, Verdict::Warning);
        assert!(verdict(Probe::Absent).detail.contains("isolation"));
        assert_eq!(verdict(Probe::Open).verdict, Verdict::Ok);
    }
}

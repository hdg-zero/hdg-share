//! Commandes. Toutes passent par le service, sauf `doctor` qui sait aussi parler de son absence.

use std::{
    fmt::Write as _,
    io::{IsTerminal as _, Read as _, Write as _},
    net::Ipv4Addr,
    path::{self, Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand};
use jiff::{Timestamp, tz::TimeZone};
use serde::Serialize;
use tokio::{
    signal::unix::{SignalKind, signal},
    time::{Instant, sleep, timeout_at},
};

use crate::{
    agent,
    doctor::{self, Verdict},
    gui,
    ipc::{Action, Client, Content},
    model::{Decision, Device, Nearby, Network, Sent, State},
    text::{count, short_fingerprint, size},
};

/// Les annonces d'une recherche s'étalent sur 2,6 s.
const SEARCH: Duration = Duration::from_secs(4);
/// Un téléphone que l'on sort de sa poche met plus de temps à se montrer.
const APPEARANCE: Duration = Duration::from_secs(10);
/// Chiffres d'empreinte demandés pour désigner un appareil qui n'est pas approuvé : ceux que l'on affiche.
const MARK: usize = 8;

#[derive(Parser)]
#[command(
    name = "hdg-share",
    version,
    about = "Échange fichiers, liens et textes avec un téléphone, par LocalSend"
)]
pub struct Cli {
    /// Sortie JSON, pour les scripts
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Résumé : réseaux, demandes et envois en cours (par défaut)
    Status,
    /// Envoie des fichiers, des dossiers ou un texte, et attend la fin
    Send {
        /// Nom d'un appareil approuvé, ou début de l'empreinte. Inutile s'il n'y en a qu'un d'approuvé
        #[arg(long = "to", value_name = "APPAREIL")]
        to: Option<String>,
        /// Envoie le texte du presse-papiers
        #[arg(long, conflicts_with = "fichiers")]
        clipboard: bool,
        /// Fichiers et dossiers. « - » lit un texte sur l'entrée standard
        #[arg(required_unless_present = "clipboard")]
        fichiers: Vec<PathBuf>,
    },
    /// Appareils visibles, à qui l'on peut envoyer
    Nearby,
    /// Accepte un envoi en attente, cette fois seulement
    Accept {
        /// Numéro de la demande, la plus ancienne par défaut
        demande: Option<u64>,
    },
    /// Accepte un envoi en attente, et les suivants du même appareil
    Approve {
        /// Numéro de la demande, la plus ancienne par défaut
        demande: Option<u64>,
    },
    /// Refuse un envoi en attente
    Refuse {
        /// Numéro de la demande, la plus ancienne par défaut
        demande: Option<u64>,
    },
    /// Interrompt un envoi en cours
    Cancel { envoi: u64 },
    /// Appareils approuvés
    Devices,
    /// Retire un appareil approuvé
    Forget {
        /// Nom, ou début de l'empreinte
        appareil: String,
    },
    /// Derniers fichiers reçus
    Files {
        /// Vide la liste, sans toucher aux fichiers
        #[arg(long)]
        clear: bool,
    },
    /// Ouvre un fichier reçu, le dernier par défaut
    Open {
        /// Numéro donné par « hdg-share files »
        fichier: Option<u64>,
        /// Montre le fichier dans son dossier
        #[arg(long)]
        folder: bool,
    },
    /// Suspend la réception, jusqu'à « resume »
    Pause,
    /// Reprend la réception
    Resume,
    /// Réseaux sur lesquels recevoir
    Network {
        #[command(subcommand)]
        command: Option<NetworkCommand>,
    },
    /// Cherche ce qui empêche de recevoir
    Doctor {
        /// Adresse du téléphone, pour vérifier que le réseau laisse passer
        #[arg(long, value_name = "IP")]
        phone: Option<Ipv4Addr>,
    },
    /// Ouvre l'interface graphique
    Ui {
        /// Ferme la fenêtre si elle est ouverte
        #[arg(long, conflicts_with = "fichiers")]
        toggle: bool,
        /// Fichiers et dossiers à proposer à l'envoi
        fichiers: Vec<PathBuf>,
    },
    /// Service de session. Lancé par systemd
    #[command(hide = true)]
    Agent,
}

#[derive(Subcommand)]
enum NetworkCommand {
    /// Réseaux connectés et choix retenus (par défaut)
    List,
    /// Reçoit sur ce réseau
    Allow {
        /// Nom ou clé, le réseau connecté par défaut
        reseau: Option<String>,
    },
    /// Ne reçoit jamais sur ce réseau
    Deny {
        /// Nom ou clé, le réseau connecté par défaut
        reseau: Option<String>,
    },
    /// Oublie le choix retenu : la question sera posée à nouveau
    Forget { reseau: String },
}

/// Styles de terminal, absents quand la sortie est redirigée.
struct Style(bool);

impl Style {
    fn new() -> Self {
        Self(std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
    }

    fn paint(&self, code: &str, text: &str) -> String {
        if self.0 { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_owned() }
    }

    fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    fn bold(&self, text: &str) -> String {
        self.paint("1", text)
    }
}

/// Écrit sans échouer si le lecteur est parti (`hdg-share files | head`).
fn write(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

fn json(value: &impl Serialize) -> anyhow::Result<()> {
    write(&(serde_json::to_string_pretty(value)? + "\n"));
    Ok(())
}

impl Cli {
    pub fn run(self) -> anyhow::Result<ExitCode> {
        match self.command {
            Some(Command::Agent) => agent::run().map(|()| ExitCode::SUCCESS),
            Some(Command::Ui { toggle, fichiers }) => {
                gui::open(toggle, &absolute(&fichiers)?).map(|()| ExitCode::SUCCESS)
            }
            command => {
                let output = Output { json: self.json, style: Style::new() };
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                runtime.block_on(output.run(command.unwrap_or(Command::Status)))
            }
        }
    }
}

struct Output {
    json: bool,
    style: Style,
}

impl Output {
    async fn run(&self, command: Command) -> anyhow::Result<ExitCode> {
        if let Command::Doctor { phone } = command {
            return self.doctor(&doctor::run(phone).await);
        }
        if let Command::Send { to, clipboard, fichiers } = command {
            let content = content(clipboard, &fichiers)?;
            return self.send(to.as_deref(), content).await;
        }
        let mut service = Client::connect().await?;
        let state = service.status().await?;
        let answer = |request, decision| Action::Answer { request, decision };
        let action = match command {
            Command::Status => return self.show(&state, |state| self.status(state)),
            Command::Devices => return self.show(&state.devices, |devices| self.devices(devices)),
            Command::Nearby => {
                service.call(Action::Announce).await?;
                sleep(SEARCH).await;
                let state = service.status().await?;
                return self.show(&state.nearby, |_| self.nearby(&state));
            }
            Command::Files { clear: false } => return self.show(&state.history, |_| self.files(&state)),
            Command::Network { command: None | Some(NetworkCommand::List) } => {
                return self.show(&state.networks, |networks| self.networks(networks));
            }
            Command::Accept { demande } => answer(demande, Decision::Accept),
            Command::Approve { demande } => answer(demande, Decision::Approve),
            Command::Refuse { demande } => answer(demande, Decision::Refuse),
            Command::Cancel { envoi } => Action::Cancel { transfer: envoi },
            Command::Forget { appareil } => {
                Action::Forget { device: find_device(&state.devices, &appareil)?.fingerprint.clone() }
            }
            Command::Files { clear: true } => Action::ClearHistory,
            Command::Open { fichier, folder } => {
                let last = state.history.first().map(|file| file.id);
                Action::Open { file: fichier.or(last).context("aucun fichier reçu")?, folder }
            }
            Command::Pause => Action::Pause { on: true },
            Command::Resume => Action::Pause { on: false },
            Command::Network { command: Some(command) } => {
                let (network, allow) = match &command {
                    NetworkCommand::List => (None, None),
                    NetworkCommand::Allow { reseau } => (reseau.as_deref(), Some(true)),
                    NetworkCommand::Deny { reseau } => (reseau.as_deref(), Some(false)),
                    NetworkCommand::Forget { reseau } => (Some(reseau.as_str()), None),
                };
                Action::Network { key: find_network(&state.networks, network)?.key.clone(), allow }
            }
            Command::Send { .. } | Command::Doctor { .. } | Command::Ui { .. } | Command::Agent => {
                return Ok(ExitCode::SUCCESS);
            }
        };
        service.call(action).await?;
        if self.json {
            json(&service.status().await?)?;
        }
        Ok(ExitCode::SUCCESS)
    }

    /// Envoie, et suit l'envoi jusqu'à sa fin. Ctrl + C l'interrompt des deux côtés.
    async fn send(&self, to: Option<&str>, content: Content) -> anyhow::Result<ExitCode> {
        let mut service = Client::connect().await?;
        let device = visible(&mut service, to).await?;
        let id = service.send(Action::Send { device, confirmed: true, content }).await?;
        let (mut interrupt, mut terminate) =
            (signal(SignalKind::interrupt())?, signal(SignalKind::terminate())?);
        let progress = !self.json && std::io::stderr().is_terminal();
        let sent = loop {
            let state = tokio::select! {
                state = service.next() => state?,
                _ = interrupt.recv() => service.cancel(id).await?,
                _ = terminate.recv() => service.cancel(id).await?,
            };
            if let Some(sent) = state.sent.iter().find(|sent| sent.id == id) {
                break sent.clone();
            }
            if progress && let Some(transfer) = state.transfers.iter().find(|transfer| transfer.id == id) {
                let line = if transfer.waiting {
                    format!("en attente de {}", transfer.device)
                } else {
                    let percent = percent(transfer.done, transfer.size);
                    format!("{percent} % · {} sur {}", transfer.files_done, count(transfer.files, "fichier"))
                };
                eprint!("\r\x1b[K{line}");
            }
        };
        if progress {
            eprint!("\r\x1b[K");
        }
        if self.json {
            json(&sent)?;
        }
        self.outcome(&sent)
    }

    fn outcome(&self, sent: &Sent) -> anyhow::Result<ExitCode> {
        let Some(error) = &sent.error else {
            if !self.json {
                write(&format!("Envoyé à {} : {}, {}\n", sent.device, sent.summary, size(sent.size)));
            }
            return Ok(ExitCode::SUCCESS);
        };
        if sent.files_done > 0 {
            bail!("{} sur {} : {error}", sent.files_done, count(sent.files, "fichier"));
        }
        bail!("rien n'a été envoyé à {} : {error}", sent.device)
    }

    fn nearby(&self, state: &State) -> String {
        if state.nearby.is_empty() {
            return format!("{}\n", nobody(state));
        }
        state.nearby.iter().fold(String::new(), |mut text, device| {
            let trust = match (device.approved, device.impostor) {
                (true, _) => "approuvé",
                (false, true) => "porte le nom d'un appareil approuvé, sans en être un",
                (false, false) => "non approuvé",
            };
            let detail = self.style.dim(&format!("{trust} · {}", device.address));
            let _ = writeln!(text, "{}  {}  {detail}", short_fingerprint(&device.fingerprint), device.name);
            text
        })
    }

    fn show<T: Serialize>(&self, value: &T, text: impl FnOnce(&T) -> String) -> anyhow::Result<ExitCode> {
        if self.json {
            json(value)?;
        } else {
            write(&text(value));
        }
        Ok(ExitCode::SUCCESS)
    }

    fn status(&self, state: &State) -> String {
        let summary = if state.paused {
            "en pause : hdg-share resume"
        } else if state.receiving {
            "prêt à recevoir"
        } else {
            "ne reçoit pas : hdg-share doctor"
        };
        let mut text = format!("{} · {summary}\n", self.style.bold(&state.name));
        let mut section = |title: &str, lines: String| {
            if !lines.is_empty() {
                let _ = write!(text, "\n{}\n{lines}", self.style.bold(title));
            }
        };
        section(
            "Problèmes",
            state.problems.iter().fold(String::new(), |lines, line| lines + "  " + line + "\n"),
        );
        section("Demandes", {
            let mut lines = String::new();
            for request in &state.requests {
                let mark = short_fingerprint(&request.fingerprint);
                let warning =
                    if request.impostor { " · porte le nom d'un appareil approuvé !" } else { "" };
                let detail = self.style.dim(&format!("{} · {mark}{warning}", request.address));
                let _ = writeln!(lines, "  {} {} : {}  {detail}", request.id, request.name, request.summary);
            }
            lines
        });
        section("Envois en cours", {
            let mut lines = String::new();
            for transfer in &state.transfers {
                let way = if transfer.outgoing { "vers" } else { "de" };
                let progress = if transfer.waiting {
                    "en attente d'une réponse".to_owned()
                } else {
                    let files = count(transfer.files, "fichier");
                    let percent = percent(transfer.done, transfer.size);
                    format!("{percent} %, {} sur {files}", transfer.files_done)
                };
                let _ = writeln!(lines, "  {} {way} {} : {progress}", transfer.id, transfer.device);
            }
            lines
        });
        section("Réseaux", self.networks(&state.networks));
        let _ = write!(
            text,
            "\n{} · {}\nDossier : {}\n",
            match state.devices.len() {
                0 => "aucun téléphone approuvé".to_owned(),
                1 => "1 téléphone approuvé".to_owned(),
                number => format!("{number} téléphones approuvés"),
            },
            match state.history.first() {
                Some(file) => format!("dernier fichier : {} ({})", file.name, date(&file.date)),
                None => "aucun fichier reçu".to_owned(),
            },
            state.folder,
        );
        text
    }

    fn networks(&self, networks: &[Network]) -> String {
        let mut text = String::new();
        for network in networks {
            let choice = match (network.allowed, network.listening) {
                (Some(true), true) => "reçoit",
                (Some(true), false) => "autorisé",
                (Some(false), _) => "jamais",
                (None, _) => "à choisir",
            };
            let mut detail = match (network.connected, &network.interface, &network.address) {
                (true, Some(interface), Some(address)) => format!("{interface}, {address}"),
                _ => "déconnecté".to_owned(),
            };
            if network.open {
                detail += " · sans mot de passe";
            }
            if let Some(problem) = &network.problem {
                detail = detail + " · " + problem;
            }
            let _ = writeln!(text, "  {choice:<10} {}  {}", network.name, self.style.dim(&detail));
        }
        text
    }

    fn devices(&self, devices: &[Device]) -> String {
        if devices.is_empty() {
            return "Aucun téléphone approuvé.\n".to_owned();
        }
        devices.iter().fold(String::new(), |mut text, device| {
            let last = device.last.as_deref().map_or("jamais".to_owned(), date);
            let detail = self.style.dim(&format!("dernier envoi : {last}"));
            let _ = writeln!(text, "{}  {}  {detail}", short_fingerprint(&device.fingerprint), device.name);
            text
        })
    }

    fn files(&self, state: &State) -> String {
        if state.history.is_empty() {
            return "Aucun fichier reçu.\n".to_owned();
        }
        state.history.iter().fold(String::new(), |mut text, file| {
            let detail =
                self.style.dim(&format!("{} · {} · {}", size(file.size), file.device, date(&file.date)));
            let _ = writeln!(text, "{:>4}  {}  {detail}", file.id, file.path);
            text
        })
    }

    fn doctor(&self, checks: &[doctor::Check]) -> anyhow::Result<ExitCode> {
        let shown = self.show(&checks, |checks| {
            let mut text = String::new();
            for check in *checks {
                let mark = match check.verdict {
                    Verdict::Ok => self.style.paint("32", "✓"),
                    Verdict::Warning => self.style.paint("33", "!"),
                    Verdict::Error => self.style.paint("31", "✗"),
                };
                let _ = writeln!(text, "{mark} {:<16} {}", check.name, check.detail);
                if let Some(fix) = &check.fix {
                    let _ = writeln!(text, "  {:<16} {}", "", self.style.paint("36", fix));
                }
            }
            text
        })?;
        let failed = checks.iter().any(|check| check.verdict == Verdict::Error);
        Ok(if failed { ExitCode::FAILURE } else { shown })
    }
}

fn percent(done: u64, size: u64) -> u64 {
    done.saturating_mul(100).checked_div(size).unwrap_or(100)
}

/// Le service n'a pas le même dossier courant.
fn absolute(paths: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    let absolute = |path: &PathBuf| {
        let path = path::absolute(path)?;
        // « . » et « dossier/.. » n'ont pas de nom : le vrai chemin en a un.
        let path = if path.file_name().is_none() { path.canonicalize()? } else { path };
        anyhow::ensure!(path.to_str().is_some(), "{} : nom illisible en UTF-8", path.display());
        Ok(path)
    };
    paths.iter().map(absolute).collect()
}

fn content(clipboard: bool, paths: &[PathBuf]) -> anyhow::Result<Content> {
    if clipboard {
        return Ok(Content::Clipboard);
    }
    if !paths.iter().any(|path| path == Path::new("-")) {
        return absolute(paths).map(Content::Files);
    }
    anyhow::ensure!(paths.len() == 1, "« - » s'emploie seul");
    let mut text = String::new();
    // Le service refuse un texte trop long : inutile d'en lire davantage.
    std::io::stdin().take(4 << 20).read_to_string(&mut text).context("lecture de l'entrée standard")?;
    Ok(Content::Text(text))
}

/// Pourquoi aucun appareil n'est visible.
fn nobody(state: &State) -> &'static str {
    if state.paused {
        "aucun appareil visible en pause : hdg-share resume"
    } else if state.receiving {
        "aucun appareil visible : ouvrez LocalSend sur le téléphone, ou cherchez la cause avec hdg-share doctor"
    } else {
        "aucun appareil visible : ce réseau n'est pas choisi, ou ne permet pas l'échange. hdg-share doctor"
    }
}

/// Attend l'appareil désigné, et rend son empreinte. Un nom ne suffit que s'il est approuvé : n'importe qui peut
/// prendre celui d'un autre. Le service envoie ensuite l'état à chaque changement.
async fn visible(service: &mut Client, wanted: Option<&str>) -> anyhow::Result<String> {
    service.call(Action::Announce).await?;
    let mut state = service.call(Action::Subscribe).await?.context("le service n'a pas donné son état")?;
    let known = match wanted {
        Some(wanted) => match find_device(&state.devices, wanted) {
            Ok(device) => Some(device.fingerprint.clone()),
            Err(error)
                if state.devices.iter().any(|device| device.name.to_lowercase() == wanted.to_lowercase()) =>
            {
                return Err(error);
            }
            Err(_) => None,
        },
        None => match state.devices.as_slice() {
            [device] => Some(device.fingerprint.clone()),
            [] => bail!("aucun appareil approuvé : hdg-share nearby, puis hdg-share send --to EMPREINTE"),
            _ => bail!("plusieurs appareils approuvés : précisez avec --to"),
        },
    };
    let end = Instant::now() + APPEARANCE;
    loop {
        if let Some(device) = find_visible(&state.nearby, known.as_deref(), wanted)? {
            return Ok(device.fingerprint.clone());
        }
        match timeout_at(end, service.next()).await {
            Ok(next) => state = next?,
            Err(_) if state.nearby.is_empty() => bail!(nobody(&state)),
            Err(_) => {
                bail!("cet appareil n'est pas visible : ouvrez LocalSend dessus, ou voyez hdg-share nearby")
            }
        }
    }
}

fn find_visible<'a>(
    nearby: &'a [Nearby],
    known: Option<&str>,
    wanted: Option<&str>,
) -> anyhow::Result<Option<&'a Nearby>> {
    if let Some(known) = known {
        return Ok(nearby.iter().find(|device| device.fingerprint == known));
    }
    let wanted = wanted.unwrap_or_default();
    let mark = mark(wanted);
    let found: Vec<_> =
        nearby.iter().filter(|device| mark.len() >= MARK && device.fingerprint.starts_with(&mark)).collect();
    if found.len() > 1 {
        bail!("plusieurs appareils ont ce début d'empreinte : donnez-la plus longue");
    }
    let same = |device: &&Nearby| device.name.to_lowercase() == wanted.to_lowercase();
    if found.is_empty()
        && let Some(stranger) = nearby.iter().find(same)
    {
        let mark = short_fingerprint(&stranger.fingerprint);
        bail!(
            "« {} » n'est pas approuvé. Si son empreinte, {mark}, est bien celle affichée par LocalSend : \
             hdg-share send --to {}",
            stranger.name,
            mark.replace(' ', "")
        );
    }
    Ok(found.first().copied())
}

/// Empreinte saisie, sans espaces. Vide si ce n'en est pas une.
fn mark(text: &str) -> String {
    let mark: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    if mark.chars().all(|c| c.is_ascii_hexdigit()) { mark } else { String::new() }
}

/// Date enregistrée, dans le fuseau de l'utilisateur.
fn date(text: &str) -> String {
    text.parse::<Timestamp>().map_or_else(
        |_| "date inconnue".to_owned(),
        |date| date.to_zoned_datetime(TimeZone::system()).strftime("%d/%m/%Y %H:%M").to_string(),
    )
}

/// Le seul élément qui répond à la recherche.
fn only<'a, T>(found: &[&'a T], what: &str) -> anyhow::Result<&'a T> {
    match found {
        [one] => Ok(*one),
        [] => bail!("{what} introuvable"),
        _ => bail!("{what} : plusieurs répondent, précisez"),
    }
}

fn find_device<'a>(devices: &'a [Device], wanted: &str) -> anyhow::Result<&'a Device> {
    let mark = mark(wanted);
    let found = devices.iter().filter(|device| {
        device.name.to_lowercase() == wanted.to_lowercase()
            || (mark.len() >= 4 && device.fingerprint.starts_with(&mark))
    });
    only(&found.collect::<Vec<_>>(), "appareil")
}

fn find_network<'a>(networks: &'a [Network], wanted: Option<&str>) -> anyhow::Result<&'a Network> {
    let found = networks.iter().filter(|network| match wanted {
        Some(wanted) => network.key == wanted || network.name.to_lowercase() == wanted.to_lowercase(),
        None => network.connected,
    });
    only(&found.collect::<Vec<_>>(), "réseau")
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_device_is_found_by_name_or_fingerprint() {
        let device = |fingerprint: &str, name: &str| Device {
            fingerprint: fingerprint.to_owned(),
            name: name.to_owned(),
            approved: String::new(),
            last: None,
        };
        let devices = [device("4F2A91C0", "Pixel"), device("4F2B0000", "iPhone"), device("AA", "iPhone")];
        assert_eq!(find_device(&devices, "pixel").unwrap().name, "Pixel");
        assert_eq!(find_device(&devices, "4f2a 91c0").unwrap().name, "Pixel");
        assert_eq!(find_device(&devices, "4F2B").unwrap().fingerprint, "4F2B0000");
        assert!(find_device(&devices, "iPhone").is_err());
        assert!(find_device(&devices, "4F2").is_err());
    }

    #[test]
    fn a_stranger_is_chosen_by_fingerprint_only() {
        let device = |fingerprint: &str, name: &str| Nearby {
            fingerprint: fingerprint.to_owned(),
            name: name.to_owned(),
            model: None,
            kind: None,
            address: String::new(),
            approved: false,
            impostor: false,
        };
        let nearby =
            [device("4F2A91C0AA", "Pixel"), device("4F2A91C0BB", "iPhone"), device("CAFE000011", "x")];
        let find = |known, wanted| find_visible(&nearby, known, wanted);
        assert_eq!(find(None, Some("cafe 0000")).unwrap().unwrap().name, "x");
        assert_eq!(find(Some("4F2A91C0BB"), Some("Pixel")).unwrap().unwrap().name, "iPhone");
        assert!(find(None, Some("CAFE")).unwrap().is_none(), "trop court pour désigner un inconnu");
        assert!(find(None, Some("absent")).unwrap().is_none());
        assert!(find(None, Some("4F2A91C0")).is_err());
        assert!(find(None, Some("pixel")).unwrap_err().to_string().contains("--to 4F2A91C0"));
    }
}

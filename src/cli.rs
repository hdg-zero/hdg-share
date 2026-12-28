//! Commandes. Toutes passent par le service, sauf `doctor` qui sait aussi parler de son absence.

use std::{
    fmt::Write as _,
    io::{IsTerminal as _, Write as _},
    net::Ipv4Addr,
    process::ExitCode,
};

use anyhow::{Context as _, bail};
use clap::{Parser, Subcommand};
use jiff::{Timestamp, tz::TimeZone};
use serde::Serialize;

use crate::{
    agent,
    doctor::{self, Verdict},
    gui,
    ipc::{Action, Client},
    model::{Decision, Device, Network, State},
    text::{count, short_fingerprint, size},
};

#[derive(Parser)]
#[command(
    name = "hdg-share",
    version,
    about = "Reçoit les fichiers, liens et textes envoyés depuis un téléphone avec LocalSend"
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
        #[arg(long)]
        toggle: bool,
    },
    /// Reçoit. Lancé par systemd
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
            Some(Command::Ui { toggle }) => gui::open(toggle).map(|()| ExitCode::SUCCESS),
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
        let mut service = Client::connect().await?;
        let state = service.status().await?;
        let answer = |request, decision| Action::Answer { request, decision };
        let action = match command {
            Command::Status => return self.show(&state, |state| self.status(state)),
            Command::Devices => return self.show(&state.devices, |devices| self.devices(devices)),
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
            Command::Doctor { .. } | Command::Ui { .. } | Command::Agent => return Ok(ExitCode::SUCCESS),
        };
        service.call(action).await?;
        if self.json {
            json(&service.status().await?)?;
        }
        Ok(ExitCode::SUCCESS)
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
                let percent = transfer.done.saturating_mul(100).checked_div(transfer.size).unwrap_or(100);
                let files = format!("{} sur {}", transfer.files_done, count(transfer.files, "fichier"));
                let _ = writeln!(lines, "  {} {} : {percent} %, {files}", transfer.id, transfer.device);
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
    let mark: String = wanted.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase();
    let is_mark = mark.len() >= 4 && mark.chars().all(|c| c.is_ascii_hexdigit());
    let found = devices.iter().filter(|device| {
        device.name.to_lowercase() == wanted.to_lowercase()
            || (is_mark && device.fingerprint.starts_with(&mark))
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
}

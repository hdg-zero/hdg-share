//! Ce que disent les notifications.

use std::{io, path::Path};

use super::{
    disk::Failure,
    inbox::Summary,
    network::Network,
    notify::{Note, Subject},
    open,
};
use crate::{
    model::{Request, Sent},
    protocol::dto::Offer,
    text::{self, Link, count, short_fingerprint, size},
};

fn information(icon: &'static str, title: &str, body: String) -> Note {
    Note {
        subject: Subject::Information,
        icon,
        title: title.to_owned(),
        body,
        buttons: Vec::new(),
        question: false,
    }
}

/// « 3 fichiers, 12 Mio », ou « un texte ».
pub(super) fn summary(offer: &Offer) -> String {
    if offer.message().is_some() {
        return "un texte".to_owned();
    }
    let total = offer.files.values().fold(0_u64, |sum, file| sum.saturating_add(file.size));
    format!("{}, {}", count(offer.files.len(), "fichier"), size(total))
}

/// Deux noms que l'on confondrait à la lecture.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub(super) fn request(request: &Request) -> Note {
    let mut body = format!(
        "Veut envoyer {}\n{} · empreinte {}",
        request.summary,
        request.address,
        short_fingerprint(&request.fingerprint)
    );
    if request.impostor {
        body.push_str("\nAttention : ce n'est pas l'appareil approuvé qui porte ce nom.");
    }
    Note {
        subject: Subject::Request(request.id),
        icon: "smartphone",
        title: request.name.clone(),
        body,
        buttons: vec![("accept", "Accepter"), ("approve", "Approuver"), ("refuse", "Refuser")],
        question: true,
    }
}

/// Le texte lui-même n'est pas montré : l'écran peut être partagé. D'un lien, seul le site l'est.
pub(super) fn copied(device: &str, characters: usize, link: Option<Link>) -> Note {
    let copied = |detail: &str| format!("Reçu de {device}\n{detail}");
    match link {
        Some(link) => Note {
            icon: "edit-paste",
            title: "Lien copié".to_owned(),
            body: copied(&link.host),
            buttons: vec![("default", "Ouvrir le lien")],
            subject: Subject::Link(link),
            question: false,
        },
        None => information("edit-paste", "Texte copié", copied(&count(characters, "caractère"))),
    }
}

pub(super) fn not_copied(device: &str, reason: &str) -> Note {
    information("dialog-error", "Texte non copié", format!("Envoyé par {device}\n{reason}"))
}

pub(super) fn no_folder(folder: &Path, error: &io::Error) -> Note {
    information("dialog-error", "Dossier de réception inaccessible", format!("{}\n{error}", folder.display()))
}

pub(super) fn too_big(device: &str, needed: u64, free: u64) -> Note {
    let body = format!("{device} envoie {}, il reste {}", size(needed), size(free));
    information("dialog-error", "Pas assez de place", body)
}

pub(super) fn received(summary: &Summary) -> Note {
    let number = summary.received.len();
    let complete = number == summary.expected;
    let first = summary.received.first();
    let mut body = format!("Reçu de {} · {}", summary.device, size(summary.size));
    if !complete {
        body = format!("{} · {number} sur {}", summary.device, count(summary.expected, "fichier"));
        body.push_str(match &summary.failure {
            Some(Failure::Full) => "\nIl n'y a plus de place sur le disque.",
            Some(Failure::Checksum) => "\nUn fichier est arrivé abîmé, et n'a pas été gardé.",
            Some(Failure::Other(_)) => "\nUn fichier n'a pas pu être écrit.",
            Some(Failure::Interrupted) | None => "\nAucun fichier incomplet n'a été gardé.",
        });
    }
    let title = match (complete, first) {
        (true, Some(path)) if number == 1 => {
            path.file_name().unwrap_or_default().to_string_lossy().into_owned()
        }
        (true, _) => format!("{} reçus", count(number, "fichier")),
        (false, _) => "Envoi interrompu".to_owned(),
    };
    let icon = if complete { "folder-download" } else { "dialog-warning" };
    let (subject, buttons) = match first {
        None => (Subject::Information, Vec::new()),
        Some(path) if number == 1 && open::is_safe(path) => {
            (Subject::File(path.clone()), vec![("default", "Ouvrir"), ("folder", "Ouvrir le dossier")])
        }
        Some(path) => (Subject::Files(path.clone()), vec![("default", "Ouvrir le dossier")]),
    };
    Note { subject, icon, title, body, buttons, question: false }
}

/// Bilan d'un envoi depuis ce poste.
pub(super) fn sent(sent: &Sent) -> Note {
    match &sent.error {
        None => {
            let detail = if sent.files == 1 { sent.summary.clone() } else { count(sent.files, "fichier") };
            information(
                "emblem-ok",
                &format!("Envoyé à {}", sent.device),
                format!("{detail}, {}", size(sent.size)),
            )
        }
        Some(error) => {
            let mut body = format!("{}\n{error}", sent.summary);
            if sent.files_done > 0 {
                body = format!("{} sur {}\n{error}", sent.files_done, count(sent.files, "fichier"));
            }
            let title = if sent.files_done > 0 { "Envoi incomplet à" } else { "Rien n'a été envoyé à" };
            information("dialog-warning", &format!("{title} {}", sent.device), body)
        }
    }
}

pub(super) fn network(network: &Network) -> Note {
    Note {
        subject: Subject::Network(network.key.clone()),
        icon: if network.wifi { "network-wireless" } else { "network-wired" },
        title: format!("Recevoir sur « {} » ?", network.name),
        body: "Votre téléphone pourra vous trouver sur ce réseau. Ne l'autorisez que chez vous ou au bureau."
            .to_owned(),
        buttons: vec![("allow", "Recevoir ici"), ("deny", "Jamais ici")],
        question: false,
    }
}

pub(super) fn port_taken(network: &str) -> Note {
    let body = format!("Le port 53317 est déjà utilisé sur « {network} ».\nhdg-share doctor dit par quoi.");
    information("dialog-warning", "hdg-share ne reçoit pas", body)
}

pub(super) fn failed(reason: &str) -> Note {
    information("dialog-error", "hdg-share", text::clean(reason, 300))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn bilan(files: &[&str], expected: usize, failure: Option<Failure>) -> Note {
        received(&Summary {
            device: "Pixel".into(),
            received: files.iter().map(PathBuf::from).collect(),
            expected,
            size: 2048,
            failure,
        })
    }

    #[test]
    fn a_received_file_can_be_opened_unless_it_is_a_program() {
        let note = bilan(&["/t/photo.jpg"], 1, None);
        assert_eq!((note.title.as_str(), note.buttons.len()), ("photo.jpg", 2));
        assert_eq!(note.body, "Reçu de Pixel · 2,0 Kio");
        assert_eq!(bilan(&["/t/a.sh"], 1, None).buttons, [("default", "Ouvrir le dossier")]);
        let note = bilan(&["/t/a", "/t/b"], 2, None);
        assert_eq!((note.title.as_str(), note.buttons.len()), ("2 fichiers reçus", 1));
    }

    #[test]
    fn an_incomplete_transfer_says_why() {
        let note = bilan(&["/t/a"], 3, Some(Failure::Full));
        assert_eq!(note.title, "Envoi interrompu");
        assert!(note.body.contains("1 sur 3 fichiers") && note.body.contains("plus de place"));
        assert!(bilan(&[], 1, Some(Failure::Full)).buttons.is_empty());
    }

    #[test]
    fn a_link_shows_only_its_site() {
        let note = copied("Pixel", 30, Link::read("https://example.org/?jeton=secret"));
        assert!(note.body.contains("example.org") && !note.body.contains("secret"));
        assert!(copied("Pixel", 1, None).body.contains("1 caractère"));
    }
}

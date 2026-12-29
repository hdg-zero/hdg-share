//! Messages du protocole. Tout ce qui est lu ici vient de l'extérieur, et n'est pas encore nettoyé.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{PORT, VERSION};

/// Présentation d'un appareil.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Device {
    pub alias: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
    /// Empreinte que l'appareil prétend avoir. Seul son certificat la prouve.
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub protocol: String,
    #[serde(default)]
    pub download: bool,
}

fn default_port() -> u16 {
    PORT
}

impl Device {
    /// Ce poste.
    pub(crate) fn local(name: &str, fingerprint: &str) -> Self {
        Self {
            alias: name.to_owned(),
            version: VERSION.to_owned(),
            device_model: Some("Linux".to_owned()),
            device_type: Some("desktop".to_owned()),
            fingerprint: fingerprint.to_owned(),
            port: PORT,
            protocol: "https".to_owned(),
            download: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Announcement {
    #[serde(flatten)]
    pub device: Device,
    #[serde(default)]
    pub announce: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Offer {
    pub info: Device,
    pub files: HashMap<String, File>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct File {
    #[serde(default)]
    pub id: String,
    pub file_name: String,
    pub size: u64,
    #[serde(default)]
    pub file_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Texte d'un message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Metadata>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Metadata {
    #[serde(default)]
    pub modified: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Accepted {
    pub session_id: String,
    /// Jeton de chaque fichier accepté.
    pub files: HashMap<String, String>,
}

impl Offer {
    /// Texte d'un message : un seul fichier texte, transmis en entier avec la demande. Un texte de plus de
    /// 16 Kio arrive sans lui, comme n'importe quel fichier.
    pub(crate) fn message(&self) -> Option<&str> {
        let mut files = self.files.values();
        let (Some(file), None) = (files.next(), files.next()) else { return None };
        let is_text = file.file_type == "text" || file.file_type.starts_with("text/");
        let preview = file.preview.as_deref().filter(|_| is_text)?;
        // Un aperçu tronqué n'est pas le texte.
        (u64::try_from(preview.len()) == Ok(file.size)).then_some(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(files: &str) -> Offer {
        serde_json::from_str(&format!(r#"{{"info":{{"alias":"Pixel"}},"files":{files}}}"#)).unwrap()
    }

    #[test]
    fn a_message_is_a_single_complete_text() {
        let one = |kind: &str, size: usize| {
            offer(&format!(
                r#"{{"a":{{"fileName":"x.txt","size":{size},"fileType":"{kind}","preview":"été"}}}}"#
            ))
        };
        assert_eq!(one("text/plain", 5).message(), Some("été"));
        assert_eq!(one("text", 5).message(), Some("été"));
        assert_eq!(one("text/plain", 500).message(), None);
        assert_eq!(one("image/png", 5).message(), None);
        assert_eq!(offer(r#"{"a":{"fileName":"x.txt","size":5,"fileType":"text/plain"}}"#).message(), None);
        assert_eq!(offer("{}").message(), None);
    }

    #[test]
    fn announcements_are_those_of_the_protocol() {
        let sent = Announcement { device: Device::local("Bureau", "AB"), announce: true };
        let json = serde_json::to_value(&sent).unwrap();
        assert_eq!(json["alias"], "Bureau");
        assert_eq!(json["announce"], true);
        assert_eq!(json["protocol"], "https");
        assert_eq!(json["deviceType"], "desktop");
        // Champs absents ou inconnus : les versions du protocole coexistent.
        let old: Announcement =
            serde_json::from_str(r#"{"alias":"A","nouveau":1,"deviceModel":null}"#).unwrap();
        assert!(!old.announce && old.device.port == PORT);
    }
}

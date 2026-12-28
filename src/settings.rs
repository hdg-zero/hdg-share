//! Réglages, dans `~/.config/hdg-share/config.toml`. Le fichier est facultatif et hdg-share n'y écrit jamais.

use std::{fs, io::ErrorKind, path::PathBuf};

use anyhow::Context as _;
use serde::Deserialize;

use crate::{paths, text};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    name: Option<String>,
    folder: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Settings {
    /// Nom sous lequel ce poste apparaît sur le téléphone.
    pub name: String,
    /// Dossier de réception.
    pub folder: PathBuf,
}

impl Settings {
    /// Un fichier invalide est une erreur : l'ignorer enverrait les fichiers dans un autre dossier.
    pub(crate) fn load() -> anyhow::Result<Self> {
        let path = paths::config()?;
        let content = match fs::read_to_string(&path) {
            Ok(content) => content,
            Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error).with_context(|| format!("lecture de {}", path.display())),
        };
        Self::read(&content).with_context(|| format!("réglages invalides : {}", path.display()))
    }

    fn read(content: &str) -> anyhow::Result<Self> {
        let file: File = toml::from_str(content)?;
        let name = file.name.map(|name| text::clean(&name, text::MAX_NAME)).filter(|name| !name.is_empty());
        let folder = match file.folder {
            Some(folder) => {
                paths::expand(&folder, &paths::home()?).context("« folder » n'est pas un chemin absolu")?
            }
            None => paths::downloads()?,
        };
        Ok(Self { name: name.unwrap_or_else(hostname), folder })
    }
}

fn hostname() -> String {
    let name = rustix::system::uname().nodename().to_string_lossy().into_owned();
    let name = text::clean(&name, text::MAX_NAME);
    if name.is_empty() { "hdg-share".to_owned() } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_optional_but_strict() {
        assert!(!Settings::read("").unwrap().name.is_empty());
        let settings = Settings::read("name = \"Bureau\"\nfolder = \"/data/reçus\"").unwrap();
        assert_eq!((settings.name.as_str(), settings.folder), ("Bureau", "/data/reçus".into()));
        assert!(Settings::read("dossier = \"/data\"").is_err());
        assert!(Settings::read("folder = \"data\"").is_err());
    }
}

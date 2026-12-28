//! Ce que hdg-share retient d'une session à l'autre : appareils approuvés, réseaux choisis, derniers fichiers.

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::{
    model::{Device, Received},
    protocol::identity::write_private,
};

const FILE: &str = "state.json";
/// Nombre de fichiers gardés dans l'historique.
const HISTORY: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KnownNetwork {
    pub name: String,
    pub wifi: bool,
    pub open: bool,
    pub allowed: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Content {
    paused: bool,
    devices: Vec<Device>,
    networks: BTreeMap<String, KnownNetwork>,
    history: Vec<Received>,
}

pub(crate) struct Store {
    folder: PathBuf,
    content: Content,
}

impl Store {
    /// Un fichier abîmé est mis de côté : repartir de rien n'approuve personne et n'ouvre aucun réseau.
    pub(crate) fn load(folder: &Path) -> anyhow::Result<Self> {
        let path = folder.join(FILE);
        let content = match fs::read(&path) {
            Ok(content) => serde_json::from_slice(&content).or_else(|error| {
                eprintln!("{} est illisible, et remplacé : {error}", path.display());
                fs::rename(&path, path.with_extension("json.abime")).map(|()| Content::default())
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Content::default()),
            Err(error) => Err(error),
        };
        let content = content.with_context(|| format!("lecture de {}", path.display()))?;
        Ok(Self { folder: folder.to_owned(), content })
    }

    /// Un envoi peut compter des centaines de fichiers : l'historique n'est écrit qu'à sa fin.
    pub(crate) fn save(&self) -> anyhow::Result<()> {
        write_private(&self.folder, FILE, &serde_json::to_vec_pretty(&self.content)?)
    }

    pub(crate) fn paused(&self) -> bool {
        self.content.paused
    }

    pub(crate) fn set_paused(&mut self, paused: bool) -> anyhow::Result<()> {
        self.content.paused = paused;
        self.save()
    }

    pub(crate) fn devices(&self) -> &[Device] {
        &self.content.devices
    }

    pub(crate) fn device(&self, fingerprint: &str) -> Option<&Device> {
        self.content.devices.iter().find(|device| device.fingerprint == fingerprint)
    }

    pub(crate) fn approve(&mut self, fingerprint: &str, name: &str, date: &str) -> anyhow::Result<()> {
        self.content.devices.retain(|device| device.fingerprint != fingerprint);
        self.content.devices.push(Device {
            fingerprint: fingerprint.to_owned(),
            name: name.to_owned(),
            approved: date.to_owned(),
            last: None,
        });
        self.save()
    }

    /// Un appareil approuvé vient d'envoyer. Son nom peut avoir changé, il ne sert qu'à l'affichage.
    pub(crate) fn used(&mut self, fingerprint: &str, name: &str, date: &str) {
        if let Some(device) = self.content.devices.iter_mut().find(|device| device.fingerprint == fingerprint)
        {
            name.clone_into(&mut device.name);
            device.last = Some(date.to_owned());
        }
    }

    /// Retire un appareil. `false` s'il n'était pas approuvé.
    pub(crate) fn forget(&mut self, fingerprint: &str) -> anyhow::Result<bool> {
        let before = self.content.devices.len();
        self.content.devices.retain(|device| device.fingerprint != fingerprint);
        self.save()?;
        Ok(self.content.devices.len() < before)
    }

    pub(crate) fn networks(&self) -> &BTreeMap<String, KnownNetwork> {
        &self.content.networks
    }

    pub(crate) fn set_network(&mut self, key: &str, network: Option<KnownNetwork>) -> anyhow::Result<()> {
        match network {
            Some(network) => drop(self.content.networks.insert(key.to_owned(), network)),
            None => drop(self.content.networks.remove(key)),
        }
        self.save()
    }

    pub(crate) fn history(&self) -> &[Received] {
        &self.content.history
    }

    /// Ajoute un fichier reçu, numéroté à la suite des autres.
    pub(crate) fn received(&mut self, mut file: Received) {
        file.id = self.content.history.first().map_or(1, |last| last.id + 1);
        self.content.history.insert(0, file);
        self.content.history.truncate(HISTORY);
    }

    pub(crate) fn clear_history(&mut self) -> anyhow::Result<()> {
        self.content.history.clear();
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Received {
        let text = |text: &str| text.to_owned();
        Received {
            id: 0,
            name: text(name),
            path: text("/x"),
            size: 1,
            device: text("Pixel"),
            date: text("d"),
        }
    }

    #[test]
    fn choices_survive_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let mut store = Store::load(folder.path()).unwrap();
        store.approve("AA", "Pixel", "hier").unwrap();
        store.approve("AA", "Pixel 9", "aujourd'hui").unwrap();
        store.set_paused(true).unwrap();
        for number in 0..60 {
            store.received(file(&number.to_string()));
        }
        store.save().unwrap();
        let mut store = Store::load(folder.path()).unwrap();
        assert!(store.paused());
        assert_eq!(store.devices().len(), 1);
        assert_eq!(store.device("AA").unwrap().name, "Pixel 9");
        assert_eq!((store.history().len(), store.history()[0].id), (HISTORY, 60));
        assert!(store.forget("AA").unwrap() && !store.forget("AA").unwrap());
        assert!(Store::load(folder.path()).unwrap().devices().is_empty());
    }

    #[test]
    fn a_damaged_file_approves_nobody() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(FILE), "{\"devices\":[{").unwrap();
        assert!(Store::load(folder.path()).unwrap().devices().is_empty());
        assert!(folder.path().join("state.json.abime").exists());
    }
}

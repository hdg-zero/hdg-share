//! Dialogue entre le service et ses clients : une ligne JSON par message, sur une socket de la session.

use anyhow::{Context as _, bail};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines},
    net::{
        UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
};

use crate::{
    model::{Decision, State},
    paths,
};

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Request {
    #[serde(default)]
    pub id: u64,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "kebab-case")]
pub(crate) enum Action {
    /// Recevoir l'état maintenant et à chaque changement.
    Subscribe,
    /// Recevoir l'état une fois.
    Status,
    Pause {
        on: bool,
    },
    Answer {
        /// La plus ancienne demande si elle n'est pas précisée.
        #[serde(default)]
        request: Option<u64>,
        decision: Decision,
    },
    Forget {
        /// Empreinte de l'appareil.
        device: String,
    },
    Network {
        key: String,
        /// `null` fait oublier le réseau.
        allow: Option<bool>,
    },
    Open {
        file: u64,
        /// Ouvrir le dossier du fichier plutôt que le fichier.
        #[serde(default)]
        folder: bool,
    },
    OpenFolder,
    Cancel {
        transfer: u64,
    },
    ClearHistory,
    /// Se présenter à nouveau aux appareils du réseau.
    Announce,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Reply<S> {
    State { state: S },
    Result { id: u64, error: Option<String> },
}

pub(crate) struct Client {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Client {
    pub(crate) async fn connect() -> anyhow::Result<Self> {
        let stream = UnixStream::connect(paths::socket()?)
            .await
            .context("le service est arrêté : systemctl --user start hdg-share-agent.service")?;
        let (reader, writer) = stream.into_split();
        Ok(Self { lines: BufReader::new(reader).lines(), writer })
    }

    /// Fait exécuter une action, et rend l'état s'il a été envoyé avant la réponse.
    pub(crate) async fn call(&mut self, action: Action) -> anyhow::Result<Option<State>> {
        let mut line = serde_json::to_vec(&Request { id: 1, action })?;
        line.push(b'\n');
        self.writer.write_all(&line).await?;
        let mut last = None;
        loop {
            match self.receive().await? {
                Reply::State { state } => last = Some(state),
                Reply::Result { error: Some(error), .. } => bail!(error),
                Reply::Result { .. } => return Ok(last),
            }
        }
    }

    pub(crate) async fn status(&mut self) -> anyhow::Result<State> {
        self.call(Action::Status).await?.context("le service n'a pas donné son état")
    }

    async fn receive(&mut self) -> anyhow::Result<Reply<State>> {
        let Some(line) = self.lines.next_line().await? else { bail!("le service s'est arrêté") };
        serde_json::from_str(&line).context("réponse illisible du service")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_plain_json() {
        let action = |text| serde_json::from_str::<Request>(text).unwrap().action;
        assert_eq!(action(r#"{"method":"subscribe"}"#), Action::Subscribe);
        assert_eq!(
            action(r#"{"id":4,"method":"answer","params":{"decision":"approve"}}"#),
            Action::Answer { request: None, decision: Decision::Approve }
        );
        assert_eq!(
            action(r#"{"method":"network","params":{"key":"a","allow":null}}"#),
            Action::Network { key: "a".into(), allow: None }
        );
    }
}

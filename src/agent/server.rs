//! Socket de la session, par laquelle la fenêtre et la ligne de commande parlent au service.

use std::{
    cell::RefCell, collections::HashMap, fs, io, os::unix::fs::PermissionsExt as _, rc::Rc, time::Duration,
};

use anyhow::{Context as _, bail};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{UnixListener, UnixStream},
    sync::mpsc,
    task::spawn_local,
};

use super::Agent;
use crate::{
    ipc::{Action, Reply, Request},
    model::State,
    paths,
};

type Line = Rc<str>;

/// Longueur maximale d'une demande : un long texte, ou des milliers de chemins.
const MAX_REQUEST: u64 = 8 << 20;

struct Client {
    lines: mpsc::Sender<Line>,
    subscribed: bool,
}

#[derive(Default)]
pub(super) struct Clients(RefCell<HashMap<u64, Client>>);

impl Clients {
    pub(super) fn any(&self) -> bool {
        self.0.borrow().values().any(|client| client.subscribed)
    }

    pub(super) fn publish(&self, state: &State) {
        let line = encode(&Reply::State { state });
        // Un client qui ne lit plus est abandonné : ses messages ne s'accumulent pas.
        self.0
            .borrow_mut()
            .retain(|_, client| !client.subscribed || client.lines.try_send(line.clone()).is_ok());
    }

    fn send(&self, id: u64, line: Line) {
        if let Some(client) = self.0.borrow().get(&id) {
            let _ = client.lines.try_send(line);
        }
    }
}

fn encode<S: serde::Serialize>(reply: &Reply<S>) -> Line {
    let mut line = serde_json::to_string(reply).unwrap_or_default();
    line.push('\n');
    line.into()
}

pub(super) async fn listen() -> anyhow::Result<UnixListener> {
    let path = paths::socket()?;
    if UnixStream::connect(&path).await.is_ok() {
        bail!("le service est déjà lancé dans cette session");
    }
    // Reste d'un arrêt brutal.
    let _ = fs::remove_file(&path);
    let open = || -> io::Result<UnixListener> {
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    };
    open().with_context(|| format!("ouverture de {}", path.display()))
}

pub(super) fn close() {
    if let Ok(path) = paths::socket() {
        let _ = fs::remove_file(path);
    }
}

pub(super) async fn accept(agent: Rc<Agent>, listener: UnixListener) {
    let mut id = 0;
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                id += 1;
                spawn_local(serve(agent.clone(), id, stream));
            }
            Err(error) => {
                eprintln!("connexion d'un client : {error}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn serve(agent: Rc<Agent>, id: u64, stream: UnixStream) {
    let (reader, mut writer) = stream.into_split();
    let (lines, mut outgoing) = mpsc::channel::<Line>(64);
    agent.clients.0.borrow_mut().insert(id, Client { lines, subscribed: false });
    // S'arrête quand le client est retiré de la liste, une fois ses derniers messages partis.
    spawn_local(async move {
        while let Some(line) = outgoing.recv().await {
            if writer.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader).take(MAX_REQUEST).read_until(b'\n', &mut line).await {
            Ok(1..) if line.ends_with(b"\n") => {}
            _ => break,
        }
        let request: Request = match serde_json::from_slice(&line) {
            Ok(request) => request,
            Err(error) => {
                let error = Some(format!("demande invalide : {error}"));
                agent.clients.send(id, encode(&Reply::<()>::Result { id: 0, error, transfer: None }));
                continue;
            }
        };
        if matches!(request.action, Action::Subscribe | Action::Status) {
            let state = agent.state();
            agent.clients.send(id, encode(&Reply::State { state }));
            if request.action == Action::Subscribe
                && let Some(client) = agent.clients.0.borrow_mut().get_mut(&id)
            {
                client.subscribed = true;
            }
        }
        // Une action peut durer : les suivantes n'attendent pas.
        let agent = agent.clone();
        spawn_local(async move {
            let (transfer, error) = match agent.perform(request.action).await {
                Ok(transfer) => (transfer, None),
                Err(error) => (None, Some(format!("{error:#}"))),
            };
            agent.clients.send(id, encode(&Reply::<()>::Result { id: request.id, error, transfer }));
        });
    }
    agent.clients.0.borrow_mut().remove(&id);
}

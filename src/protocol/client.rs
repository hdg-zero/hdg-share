//! Requêtes vers un autre appareil : se présenter, proposer des fichiers, les envoyer. Une connexion ne sort que
//! par l'interface du réseau choisi, et n'aboutit que si l'appareil a le certificat attendu.

use std::{
    io,
    net::SocketAddrV4,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use anyhow::Context as _;
use http_body_util::{BodyExt as _, Limited};
use hyper::{
    Request, StatusCode,
    body::{Body, Bytes, Frame, SizeHint},
    client::conn::http1::SendRequest,
    header,
};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use socket2::{Domain, Protocol, Socket, TcpKeepalive, Type};
use tokio::{
    net::{TcpSocket, TcpStream},
    sync::mpsc,
    task::{JoinHandle, spawn_local},
    time::timeout,
};
use tokio_rustls::TlsConnector;
use url::form_urlencoded;

use super::{
    dto::{Accepted, Device, Offer},
    identity::{Identity, fingerprint},
    tls,
};

/// Attente d'une adresse où il n'y a peut-être personne : une recherche en essaie des centaines.
const GLANCE: Duration = Duration::from_secs(1);

/// Un téléphone du même réseau répond en quelques millisecondes, sauf s'il sort de veille.
const PATIENCE: Duration = Duration::from_secs(3);
/// Sans aucun signe du téléphone pendant ce temps, le noyau coupe la connexion.
const LOST: Duration = Duration::from_secs(30);
/// Une réponse compte un jeton par fichier.
const MAX_ANSWER: usize = 4 << 20;

/// Où joindre un appareil, et l'empreinte qu'il doit prouver.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub interface: String,
    pub address: SocketAddrV4,
    pub fingerprint: String,
}

#[derive(Debug)]
pub(crate) enum Failure {
    /// L'appareil a répondu autre chose qu'un accord.
    Status(StatusCode),
    /// Pas de réponse, ou une réponse qui n'en est pas une.
    Lost(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Lost(error.into())
    }
}

/// Contenu d'une requête, dont la longueur est toujours connue d'avance.
pub(crate) enum Content {
    Whole(Bytes),
    /// Morceaux lus au rythme où le réseau les prend. `sent` est appelé pour chacun.
    Stream {
        chunks: mpsc::Receiver<io::Result<Bytes>>,
        left: u64,
        sent: Box<dyn Fn(usize)>,
    },
}

impl Body for Content {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        match self.get_mut() {
            Self::Whole(bytes) if bytes.is_empty() => Poll::Ready(None),
            Self::Whole(bytes) => Poll::Ready(Some(Ok(Frame::data(std::mem::take(bytes))))),
            Self::Stream { chunks, left, sent } => chunks.poll_recv(context).map(|chunk| {
                Some(chunk?.map(|chunk| {
                    *left = left.saturating_sub(chunk.len() as u64);
                    sent(chunk.len());
                    Frame::data(chunk)
                }))
            }),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.left() == 0
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left())
    }
}

impl Content {
    fn left(&self) -> u64 {
        match self {
            Self::Whole(bytes) => bytes.len() as u64,
            Self::Stream { left, .. } => *left,
        }
    }
}

/// Connexion à un appareil, coupée quand on la lâche.
pub(crate) struct Connection {
    host: String,
    /// Empreinte du certificat que l'appareil a présenté, et dont il détient la clé.
    fingerprint: String,
    sender: SendRequest<Content>,
    driver: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

impl Connection {
    pub(crate) async fn open(identity: &Identity, target: &Target) -> anyhow::Result<Self> {
        let opened = async {
            let stream = Self::reach(&target.interface, target.address).await?;
            Self::secure(identity, stream, target.address, Some(&target.fingerprint)).await
        };
        timeout(PATIENCE, opened).await.context("pas de réponse")?
    }

    async fn reach(interface: &str, address: SocketAddrV4) -> io::Result<TcpStream> {
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        socket.bind_device(Some(interface.as_bytes()))?;
        socket.set_nonblocking(true)?;
        // Un téléphone parti pendant que l'on attend sa réponse ne laisse pas de connexion fantôme.
        let alive = TcpKeepalive::new().with_time(LOST / 3).with_interval(LOST / 6).with_retries(4);
        socket.set_tcp_keepalive(&alive)?;
        socket.set_tcp_user_timeout(Some(LOST))?;
        let stream = TcpSocket::from_std_stream(socket.into()).connect(address.into()).await?;
        stream.set_nodelay(true)?;
        Ok(stream)
    }

    async fn secure(
        identity: &Identity,
        stream: TcpStream,
        address: SocketAddrV4,
        expected: Option<&str>,
    ) -> anyhow::Result<Self> {
        let config = Arc::new(tls::client(identity, expected)?);
        let name = ServerName::IpAddress((*address.ip()).into());
        let stream = TlsConnector::from(config).connect(name, stream).await?;
        let certificates = stream.get_ref().1.peer_certificates();
        let fingerprint =
            fingerprint(certificates.and_then(<[_]>::first).context("aucun certificat présenté")?);
        let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
        // L'erreur d'une connexion est aussi celle de la requête en cours.
        let driver = spawn_local(async move { drop(connection.await) });
        Ok(Self { host: address.to_string(), fingerprint, sender, driver })
    }

    /// L'appareil n'a pas fermé la connexion depuis la dernière requête.
    pub(crate) async fn is_open(&mut self) -> bool {
        self.sender.ready().await.is_ok()
    }

    async fn post(
        &mut self,
        route: &str,
        query: &[(&str, &str)],
        kind: &str,
        content: Content,
    ) -> Result<(StatusCode, Bytes), Failure> {
        let mut path = format!("/api/localsend/v2/{route}");
        if !query.is_empty() {
            let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(query).finish();
            path = path + "?" + &query;
        }
        let request = Request::post(path)
            .header(header::HOST, &self.host)
            .header(header::CONTENT_TYPE, kind)
            // hyper l'omet quand il n'y a rien à envoyer, et certains serveurs l'exigent.
            .header(header::CONTENT_LENGTH, content.left())
            .body(content)?;
        self.sender.ready().await?;
        let response = self.sender.send_request(request).await?;
        let status = response.status();
        let answer = Limited::new(response.into_body(), MAX_ANSWER).collect().await;
        if !status.is_success() {
            return Err(Failure::Status(status));
        }
        let answer = answer.map_err(|error| anyhow::anyhow!("réponse illisible : {error}"))?;
        Ok((status, answer.to_bytes()))
    }

    /// Propose des fichiers et attend la décision, sans limite de temps. `None` si l'appareil a déjà tout,
    /// comme pour un texte.
    pub(crate) async fn prepare(&mut self, offer: &Offer) -> Result<Option<Accepted>, Failure> {
        let content = Content::Whole(serde_json::to_vec(offer)?.into());
        let (status, answer) = self.post("prepare-upload", &[], "application/json", content).await?;
        if status == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        Ok(Some(serde_json::from_slice(&answer)?))
    }

    pub(crate) async fn upload(
        &mut self,
        session: &str,
        file: &str,
        token: &str,
        content: Content,
    ) -> Result<(), Failure> {
        let query = [("sessionId", session), ("fileId", file), ("token", token)];
        self.post("upload", &query, "application/octet-stream", content).await.map(drop)
    }
}

/// Présente ce poste à un appareil : c'est ce qui le fait apparaître dans sa liste.
pub(crate) async fn register(identity: &Identity, local: &Device, target: &Target) -> Result<(), Failure> {
    let content = Content::Whole(serde_json::to_vec(local)?.into());
    let mut connection = Connection::open(identity, target).await?;
    timeout(PATIENCE, connection.post("register", &[], "application/json", content)).await?.map(drop)
}

/// Se présente à une adresse sans savoir qui s'y trouve, et rend l'appareil qui répond. Son empreinte est celle du
/// certificat qu'il a prouvé détenir, quoi qu'il annonce.
pub(crate) async fn find(
    identity: &Identity,
    local: &Device,
    interface: &str,
    address: SocketAddrV4,
) -> Result<Device, Failure> {
    let stream = timeout(GLANCE, Connection::reach(interface, address)).await??;
    let answered = async {
        let mut connection = Connection::secure(identity, stream, address, None).await?;
        let content = Content::Whole(serde_json::to_vec(local)?.into());
        let (_, answer) = connection.post("register", &[], "application/json", content).await?;
        let device: Device = serde_json::from_slice(&answer)?;
        let fingerprint = connection.fingerprint.clone();
        // La réponse ne redit ni le port ni le protocole : ce sont ceux qui viennent de servir.
        Ok(Device { fingerprint, port: address.port(), protocol: "https".to_owned(), ..device })
    };
    timeout(PATIENCE, answered).await?
}

/// Prévient l'appareil que la suite ne viendra pas. Sans accord encore, l'envoi n'a pas de numéro.
pub(crate) async fn cancel(
    identity: &Identity,
    target: &Target,
    session: Option<&str>,
) -> Result<(), Failure> {
    let query: Vec<_> = session.iter().map(|session| ("sessionId", *session)).collect();
    let mut connection = Connection::open(identity, target).await?;
    let content = Content::Whole(Bytes::new());
    timeout(PATIENCE, connection.post("cancel", &query, "application/json", content)).await?.map(drop)
}

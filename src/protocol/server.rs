//! Serveur HTTPS des autres appareils. Il borne ce qu'un inconnu peut consommer, lit les demandes et les
//! confie à un `Receiver`, qui décide. Une connexion n'a d'identité que celle de son certificat.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Display,
    future::Future,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddrV4},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use http_body_util::{BodyExt as _, Full, LengthLimitError, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Serialize, de::DeserializeOwned};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use tokio::{
    net::{TcpListener, TcpStream},
    task::spawn_local,
    time::{sleep, timeout},
};
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

use super::{
    PORT,
    dto::{Accepted, Device, Offer},
    identity::{Identity, fingerprint},
    tls,
};

const MAX_CONNECTIONS: usize = 64;
const MAX_PER_ADDRESS: usize = 8;
const HANDSHAKE: Duration = Duration::from_secs(10);
/// Attente d'une requête, y compris entre deux requêtes d'une même connexion.
const HEADERS: Duration = Duration::from_secs(30);
/// Silence au-delà duquel un téléphone est considéré comme parti.
const SILENCE: Duration = Duration::from_secs(60);
const SMALL_BODY: usize = 64 * 1024;

/// Auteur d'une requête.
#[derive(Clone, Debug)]
pub(crate) struct Peer {
    pub ip: Ipv4Addr,
    /// Empreinte prouvée par la négociation TLS, absente si l'appareil n'a pas montré de certificat.
    pub fingerprint: Option<String>,
}

/// Refus, dont le message s'affiche sur le téléphone.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub status: StatusCode,
    pub message: String,
}

impl Refusal {
    pub(crate) fn new(status: StatusCode, message: impl Display) -> Self {
        Self { status, message: message.to_string() }
    }
}

pub(crate) struct Upload {
    pub session: String,
    pub file: String,
    pub token: String,
}

/// Ce qui décide du sort des demandes.
pub(crate) trait Receiver: 'static {
    fn local(&self) -> Device;

    /// Taille maximale de la description d'un envoi, en octets.
    fn offer_limit(&self, peer: &Peer) -> usize;

    fn register(&self, peer: &Peer, device: &Device);

    /// Répond à une proposition d'envoi. `None` si tout est déjà reçu, comme pour un texte. L'attente est
    /// abandonnée si le téléphone raccroche.
    fn prepare(&self, peer: &Peer, offer: Offer) -> impl Future<Output = Result<Option<Accepted>, Refusal>>;

    fn upload(
        &self,
        peer: &Peer,
        upload: Upload,
        content: Content,
    ) -> impl Future<Output = Result<(), Refusal>>;

    fn cancel(&self, peer: &Peer, session: Option<&str>);
}

/// Contenu d'un fichier en cours de réception.
pub(crate) struct Content(Incoming);

impl Content {
    /// Morceau suivant, ou `None` à la fin. Une coupure ou un long silence est une erreur, jamais une fin.
    pub(crate) async fn next(&mut self) -> io::Result<Option<Bytes>> {
        loop {
            let frame = timeout(SILENCE, self.0.frame()).await.map_err(|_| io::ErrorKind::TimedOut)?;
            let Some(frame) = frame else { return Ok(None) };
            if let Ok(data) = frame.map_err(io::Error::other)?.into_data()
                && !data.is_empty()
            {
                return Ok(Some(data));
            }
        }
    }
}

/// Ouvre le port sur une seule interface : le noyau écarte les connexions arrivées par une autre, sans que le
/// service ait à les voir.
pub(crate) fn listen(interface: &str) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
    // Permet de rouvrir le port juste après l'avoir fermé.
    socket.set_reuse_address(true)?;
    socket.bind_device(Some(interface.as_bytes()))?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())?;
    socket.listen(32)?;
    socket.set_nonblocking(true)?;
    TcpListener::from_std(socket.into())
}

pub(crate) struct Server<R> {
    receiver: Rc<R>,
    tls: TlsAcceptor,
    /// Connexions ouvertes par adresse, tous réseaux confondus.
    open: RefCell<HashMap<Ipv4Addr, usize>>,
}

impl<R: Receiver> Server<R> {
    pub(crate) fn new(receiver: Rc<R>, identity: &Identity) -> anyhow::Result<Rc<Self>> {
        let tls = TlsAcceptor::from(Arc::new(tls::server(identity)?));
        Ok(Rc::new(Self { receiver, tls, open: RefCell::default() }))
    }

    /// Accepte les connexions, sans fin. Chacune est coupée quand `cancelled` l'est.
    pub(crate) async fn run(self: Rc<Self>, listener: TcpListener, cancelled: CancellationToken) {
        loop {
            let (stream, address) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) => {
                    // Le plus souvent, plus de descripteur libre : insister bouclerait à vide.
                    eprintln!("connexion refusée : {error}");
                    sleep(Duration::from_millis(200)).await;
                    continue;
                }
            };
            let IpAddr::V4(ip) = address.ip() else { continue };
            let Some(slot) = Slot::take(&self, ip) else { continue };
            let (server, cancelled) = (self.clone(), cancelled.clone());
            spawn_local(async move {
                let _slot = slot;
                tokio::select! {
                    () = cancelled.cancelled() => {}
                    () = server.serve(stream, ip) => {}
                }
            });
        }
    }

    async fn serve(&self, stream: TcpStream, ip: Ipv4Addr) {
        let _ = stream.set_nodelay(true);
        // Un téléphone parti pendant que l'on attend une réponse ici ne laisse pas de connexion fantôme.
        let alive =
            socket2::TcpKeepalive::new().with_time(SILENCE / 4).with_interval(SILENCE / 12).with_retries(3);
        let _ = SockRef::from(&stream).set_tcp_keepalive(&alive);
        let Ok(Ok(stream)) = timeout(HANDSHAKE, self.tls.accept(stream)).await else { return };
        let certificate = stream.get_ref().1.peer_certificates().and_then(<[_]>::first);
        let peer = Peer { ip, fingerprint: certificate.map(fingerprint) };
        let service = service_fn(|request| async {
            let response = self.answer(&peer, request).await;
            Ok::<_, hyper::Error>(response.unwrap_or_else(|refusal| {
                json(refusal.status, &serde_json::json!({ "message": refusal.message }))
            }))
        });
        // Une connexion coupée par l'autre bout n'a rien d'anormal.
        let _ = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(HEADERS)
            .max_buf_size(128 * 1024)
            .serve_connection(TokioIo::new(stream), service)
            .await;
    }

    async fn answer(
        &self,
        peer: &Peer,
        request: Request<Incoming>,
    ) -> Result<Response<Full<Bytes>>, Refusal> {
        let path = request.uri().path();
        let Some(route) =
            path.strip_prefix("/api/localsend/v2/").or_else(|| path.strip_prefix("/api/localsend/v1/"))
        else {
            return Err(Refusal::new(StatusCode::NOT_FOUND, "Adresse inconnue"));
        };
        let old = path.contains("/v1/");
        let query: HashMap<String, String> =
            url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .into_owned()
                .collect();
        let post = request.method() == Method::POST;
        match (route, old) {
            ("info", _) if request.method() == Method::GET => {
                Ok(json(StatusCode::OK, &self.receiver.local()))
            }
            ("register", false) if post => {
                let device: Device = read(request.into_body(), SMALL_BODY).await?;
                self.receiver.register(peer, &device);
                Ok(json(StatusCode::OK, &self.receiver.local()))
            }
            ("prepare-upload", false) if post => {
                let offer = read(request.into_body(), self.receiver.offer_limit(peer)).await?;
                Ok(match self.receiver.prepare(peer, offer).await? {
                    Some(accepted) => json(StatusCode::OK, &accepted),
                    None => empty(StatusCode::NO_CONTENT),
                })
            }
            ("upload", false) if post => {
                let get = |key| {
                    let missing = || Refusal::new(StatusCode::BAD_REQUEST, "Demande incomplète");
                    query.get(key).cloned().ok_or_else(missing)
                };
                let upload =
                    Upload { session: get("sessionId")?, file: get("fileId")?, token: get("token")? };
                self.receiver.upload(peer, upload, Content(request.into_body())).await?;
                Ok(empty(StatusCode::OK))
            }
            ("cancel", false) if post => {
                self.receiver.cancel(peer, query.get("sessionId").map(String::as_str));
                Ok(empty(StatusCode::OK))
            }
            _ => Err(Refusal::new(StatusCode::NOT_FOUND, "Adresse inconnue")),
        }
    }
}

async fn read<T: DeserializeOwned>(body: Incoming, limit: usize) -> Result<T, Refusal> {
    let read = timeout(SILENCE, Limited::new(body, limit).collect()).await;
    let body = read.map_err(|_| Refusal::new(StatusCode::REQUEST_TIMEOUT, "Demande trop lente"))?;
    let body = body.map_err(|error| {
        if error.is::<LengthLimitError>() {
            Refusal::new(StatusCode::PAYLOAD_TOO_LARGE, "Trop de fichiers en une fois")
        } else {
            Refusal::new(StatusCode::BAD_REQUEST, "Demande interrompue")
        }
    })?;
    // Le détail de l'erreur pourrait citer un texte envoyé.
    serde_json::from_slice(&body.to_bytes())
        .map_err(|_| Refusal::new(StatusCode::BAD_REQUEST, "Demande illisible"))
}

fn json(status: StatusCode, content: &impl Serialize) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::from(serde_json::to_vec(content).unwrap_or_default()));
    *response.status_mut() = status;
    response.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
    response
}

fn empty(status: StatusCode) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::default());
    *response.status_mut() = status;
    response
}

/// Place d'une connexion, rendue à sa fin.
struct Slot<R: Receiver> {
    server: Rc<Server<R>>,
    ip: Ipv4Addr,
}

impl<R: Receiver> Slot<R> {
    fn take(server: &Rc<Server<R>>, ip: Ipv4Addr) -> Option<Self> {
        let mut open = server.open.borrow_mut();
        if open.values().sum::<usize>() >= MAX_CONNECTIONS
            || open.get(&ip).is_some_and(|&n| n >= MAX_PER_ADDRESS)
        {
            return None;
        }
        *open.entry(ip).or_default() += 1;
        Some(Self { server: server.clone(), ip })
    }
}

impl<R: Receiver> Drop for Slot<R> {
    fn drop(&mut self) {
        let mut open = self.server.open.borrow_mut();
        if let Some(number) = open.get_mut(&self.ip) {
            *number -= 1;
            if *number == 0 {
                open.remove(&self.ip);
            }
        }
    }
}

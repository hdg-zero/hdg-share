//! Requêtes vers un autre appareil. Aujourd'hui, la seule est la présentation de ce poste.

use std::{net::SocketAddrV4, sync::Arc, time::Duration};

use anyhow::{Context as _, bail};
use http_body_util::Full;
use hyper::{Request, body::Bytes, header};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::{net::TcpSocket, time::timeout};
use tokio_rustls::TlsConnector;

use super::{dto::Device, identity::Identity, tls};

/// Un téléphone du même réseau répond en quelques millisecondes, sauf s'il sort de veille.
const PATIENCE: Duration = Duration::from_secs(3);

/// Présente ce poste à l'appareil qui vient de s'annoncer : c'est ce qui le fait apparaître dans sa liste.
/// La connexion ne sort que par `interface`, et n'aboutit que si l'appareil a le certificat annoncé.
pub(crate) async fn register(
    identity: &Identity,
    local: &Device,
    interface: &str,
    address: SocketAddrV4,
    fingerprint: &str,
) -> anyhow::Result<()> {
    timeout(PATIENCE, async {
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        socket.bind_device(Some(interface.as_bytes()))?;
        socket.set_nonblocking(true)?;
        let stream = TcpSocket::from_std_stream(socket.into()).connect(address.into()).await?;
        stream.set_nodelay(true)?;
        let config = Arc::new(tls::client(identity, fingerprint)?);
        let name = ServerName::IpAddress((*address.ip()).into());
        let stream = TlsConnector::from(config).connect(name, stream).await?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
        let request = Request::post("/api/localsend/v2/register")
            .header(header::HOST, address.to_string())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Full::new(Bytes::from(serde_json::to_vec(local)?)))?;
        tokio::select! {
            response = sender.send_request(request) => {
                let status = response?.status();
                if !status.is_success() {
                    bail!("réponse {status}");
                }
                Ok(())
            }
            result = connection => { result?; bail!("connexion fermée sans réponse") }
        }
    })
    .await
    .context("pas de réponse")?
}

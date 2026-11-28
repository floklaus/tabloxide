//! Makes the gRPC channel to an InfluxDB 3 server from a connection profile, and
//! maps the failures of a connection.

use crate::client::Client;
use crate::tls;
use hyper_util::rt::TokioIo;
use std::error::Error;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::{
    ConnectError, ConnectErrorKind, ConnectionProfile, Secret, ServerInfo, TlsMode,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::transport::{Channel, Endpoint, Uri};

/// The interval of the HTTP/2 keep-alive. It finds a connection that a firewall closed.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// The longest wait for the version of the server. A connection without a version
/// text is better than a connection that waits.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// What the connector needs from a profile. It has the token, thus it has no `Debug`.
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub database: String,
    /// The value of the header `authorization`. `None` for a server without tokens.
    pub authorization: Option<MetadataValue<Ascii>>,
    pub connect_timeout: Duration,
}

/// How the connector uses TLS for one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Plain,
    /// TLS without a check of the certificate.
    Tls,
    /// TLS with a check of the certificate chain and of the host name.
    VerifiedTls,
}

fn invalid(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::InvalidConfiguration, message)
}

fn is_valid_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

/// Puts an IPv6 address in brackets, as a URI needs it.
fn host_part(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    }
}

/// Reads the settings of a profile.
///
/// # Errors
///
/// Returns an error if the host, the database, the token, or a parameter is not valid.
pub fn settings(
    profile: &ConnectionProfile,
    token: Option<&Secret>,
) -> Result<Settings, ConnectError> {
    let host = profile.host.trim().trim_matches(['[', ']']).to_owned();
    if !is_valid_host(&host) {
        return Err(invalid("Enter a host name or an IP address."));
    }
    let database = profile.database.trim().to_owned();
    if database.is_empty() {
        return Err(invalid(
            "Enter the name of the database. An InfluxDB 3 connection reads one database.",
        ));
    }
    if let Some(name) = profile.params.keys().next() {
        return Err(invalid(format!(
            "The parameter `{name}` is not supported. The InfluxDB connector has no parameters."
        )));
    }
    let authorization = match token.map(Secret::expose).filter(|token| !token.is_empty()) {
        Some(token) => {
            let mut value: MetadataValue<Ascii> = format!("Bearer {token}")
                .parse()
                .map_err(|_| invalid("The token has characters that are not allowed."))?;
            value.set_sensitive(true);
            Some(value)
        }
        None => None,
    };
    Ok(Settings {
        host,
        port: profile.port,
        database,
        authorization,
        connect_timeout: Duration::from_secs(u64::from(profile.connect_timeout_secs.max(1))),
    })
}

trait Io: AsyncRead + AsyncWrite + Send {}
impl<T: AsyncRead + AsyncWrite + Send> Io for T {}

type BoxError = Box<dyn Error + Send + Sync>;

/// Opens the TCP connection, and the TLS session if `config` has a value.
async fn open_stream(
    host: String,
    port: u16,
    config: Option<Arc<ClientConfig>>,
) -> Result<TokioIo<Pin<Box<dyn Io>>>, BoxError> {
    let stream = TcpStream::connect((host.as_str(), port)).await?;
    stream.set_nodelay(true)?;
    let io: Pin<Box<dyn Io>> = match config {
        None => Box::pin(stream),
        Some(config) => {
            let name = ServerName::try_from(host)?;
            Box::pin(TlsConnector::from(config).connect(name, stream).await?)
        }
    };
    Ok(TokioIo::new(io))
}

/// Connects with one transport. The channel uses HTTP/2, as gRPC needs it.
async fn channel(settings: &Settings, transport: Transport) -> Result<Channel, BoxError> {
    let authority = format!("{}:{}", host_part(&settings.host), settings.port);
    let config = match transport {
        Transport::Plain => None,
        Transport::Tls => Some(tls::without_check()?),
        Transport::VerifiedTls => Some(tls::with_check()?),
    };
    // The connector of this file makes the TLS session. Thus the address has `http`,
    // and `origin` gives the requests the scheme `https`.
    let mut endpoint = Endpoint::from_shared(format!("http://{authority}"))?
        .connect_timeout(settings.connect_timeout)
        .http2_keep_alive_interval(KEEP_ALIVE)
        .keep_alive_while_idle(true)
        .user_agent(concat!(
            "tabloxide-connector-influxdb/",
            env!("CARGO_PKG_VERSION")
        ))?;
    if config.is_some() {
        endpoint = endpoint.origin(format!("https://{authority}").parse::<Uri>()?);
    }
    let (host, port) = (settings.host.clone(), settings.port);
    let connector =
        tower::service_fn(move |_: Uri| open_stream(host.clone(), port, config.clone()));
    let connect = endpoint.connect_with_connector(connector);
    match tokio::time::timeout(settings.connect_timeout, connect).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(Box::new(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "The server did not answer in the connection timeout.",
        ))),
    }
}

/// Returns the first error of type `T` in the chain of causes of `error`.
fn cause<'a, T: Error + 'static>(error: &'a (dyn Error + 'static)) -> Option<&'a T> {
    let mut current = Some(error);
    while let Some(error) = current {
        if let Some(found) = error.downcast_ref::<T>() {
            return Some(found);
        }
        current = error.source();
    }
    None
}

/// The last cause of `error`. It has the most exact text.
fn root_text(error: &(dyn Error + 'static)) -> String {
    let mut current = error;
    while let Some(source) = current.source() {
        current = source;
    }
    current.to_string()
}

/// Maps a failure of the transport to a connection error with advice.
fn transport_error(error: &(dyn Error + 'static)) -> ConnectError {
    use std::io::ErrorKind;
    if cause::<tokio_rustls::rustls::Error>(error).is_some() {
        return ConnectError::new(ConnectErrorKind::Tls, root_text(error));
    }
    let kind = match cause::<std::io::Error>(error).map(std::io::Error::kind) {
        Some(ErrorKind::TimedOut) => ConnectErrorKind::Timeout,
        Some(ErrorKind::InvalidData | ErrorKind::InvalidInput) => ConnectErrorKind::Tls,
        Some(_) => ConnectErrorKind::Unreachable,
        None => ConnectErrorKind::Other,
    };
    ConnectError::new(kind, root_text(error))
}

/// Maps a gRPC status of the first request to a connection error with advice.
pub fn status_error(status: &tonic::Status, database: &str) -> ConnectError {
    use tonic::Code;
    let message = status.message();
    let lower = message.to_lowercase();
    // A status with a cause comes from the connection, not from the server: the
    // connection opened, but the exchange in HTTP/2 failed. The gRPC code of such a
    // status depends on the moment of the failure.
    if std::error::Error::source(status).is_some() || is_protocol_text(&lower) {
        return not_influxdb3(message);
    }
    if lower.contains("database not found") || lower.contains("namespace not found") {
        return ConnectError::new(
            ConnectErrorKind::DatabaseNotFound,
            format!("The server has no database `{database}`."),
        );
    }
    match status.code() {
        // The protocol sends the kind and the detail. Thus the detail tells what to
        // check: the advice of the kind names a user and a password.
        Code::Unauthenticated | Code::PermissionDenied => ConnectError::new(
            ConnectErrorKind::Authentication,
            format!(
                "The server refused the token. Check the token, and that it can read the \
                 database `{database}`. {message}"
            )
            .trim(),
        ),
        Code::NotFound => ConnectError::new(
            ConnectErrorKind::DatabaseNotFound,
            format!("The server has no database `{database}`."),
        ),
        Code::DeadlineExceeded => ConnectError::new(ConnectErrorKind::Timeout, message),
        Code::Unimplemented => not_influxdb3(message),
        Code::Unavailable => ConnectError::new(ConnectErrorKind::Unreachable, message),
        _ => ConnectError::new(ConnectErrorKind::Other, message),
    }
}

fn is_protocol_text(lower: &str) -> bool {
    [
        "h2 protocol",
        "http2",
        "frame",
        "protocol error",
        "broken pipe",
        "connection reset",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

/// The answer of a server that does not speak gRPC, for example InfluxDB 1 or 2.
fn not_influxdb3(message: &str) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Other,
        format!(
            "The server did not answer as InfluxDB 3 does. Check the port, and that the \
             server is InfluxDB 3. This connector does not connect to InfluxDB 1 or 2. {message}"
        )
        .trim(),
    )
}

/// The transports to try for a TLS mode, in sequence.
fn transports(mode: TlsMode) -> &'static [Transport] {
    match mode {
        TlsMode::Disable => &[Transport::Plain],
        // As for PostgreSQL: TLS if the server has it, else a plain connection.
        TlsMode::Prefer => &[Transport::Tls, Transport::Plain],
        TlsMode::Require => &[Transport::Tls],
        TlsMode::VerifyFull => &[Transport::VerifiedTls],
    }
}

/// Connects, checks the token and the database, and reads the server version.
///
/// # Errors
///
/// Returns an error if a setting is not valid, if the server does not answer, or if
/// the server refuses the token or the database.
pub async fn open(
    profile: &ConnectionProfile,
    token: Option<&Secret>,
) -> Result<(Client, ServerInfo), ConnectError> {
    let settings = settings(profile, token)?;
    open_with(&settings, transports(profile.tls_mode)).await
}

/// Tries the transports in sequence. Only a failure to connect lets the next
/// transport try. After a connection exists, its answer is final. Thus the token
/// never goes to a plain connection after a server accepted TLS.
async fn open_with(
    settings: &Settings,
    transports: &[Transport],
) -> Result<(Client, ServerInfo), ConnectError> {
    let mut last = None;
    for transport in transports {
        let channel = match channel(settings, *transport).await {
            Ok(channel) => channel,
            Err(error) => {
                last = Some(transport_error(error.as_ref()));
                continue;
            }
        };
        let client = Client::new(channel, settings);
        // The connection timeout is also the limit for the first answer of the server.
        return match tokio::time::timeout(settings.connect_timeout, client.check()).await {
            Ok(Ok(())) => {
                let limit = settings.connect_timeout.min(VERSION_TIMEOUT);
                let version = client.version(limit).await;
                Ok((client, ServerInfo { version }))
            }
            Ok(Err(status)) => Err(status_error(&status, &settings.database)),
            Err(_) => Err(ConnectError::new(
                ConnectErrorKind::Timeout,
                "The server accepted the connection, but it did not answer in the \
                 connection timeout.",
            )),
        };
    }
    Err(last.unwrap_or_else(|| {
        ConnectError::new(ConnectErrorKind::Other, "The connection did not open.")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tabloxide_core::Engine;

    fn profile() -> ConnectionProfile {
        let mut profile = ConnectionProfile::template();
        profile.engine = Engine::new("influxdb");
        profile.host = "localhost".to_owned();
        profile.port = 8181;
        profile.database = "sensors".to_owned();
        profile
    }

    #[test]
    fn the_settings_have_the_database_and_a_bearer_token() {
        let token = Secret::new("apiv3_abc".to_owned());

        let settings = settings(&profile(), Some(&token)).unwrap();

        assert_eq!(settings.database, "sensors");
        let header = settings.authorization.unwrap();
        assert_eq!(header.to_str().unwrap(), "Bearer apiv3_abc");
        assert!(header.is_sensitive(), "a log must not show the token");
    }

    #[test]
    fn a_profile_without_a_token_sends_no_header() {
        let empty = Secret::new(String::new());

        assert!(settings(&profile(), None).unwrap().authorization.is_none());
        assert!(
            settings(&profile(), Some(&empty))
                .unwrap()
                .authorization
                .is_none()
        );
    }

    #[test]
    fn the_settings_need_a_host_and_a_database() {
        let mut no_database = profile();
        no_database.database = "  ".to_owned();
        let mut bad_host = profile();
        bad_host.host = "local host/".to_owned();

        let database = settings(&no_database, None).err().unwrap();
        let host = settings(&bad_host, None).err().unwrap();

        assert_eq!(database.kind, ConnectErrorKind::InvalidConfiguration);
        assert!(database.detail.contains("name of the database"));
        assert_eq!(host.kind, ConnectErrorKind::InvalidConfiguration);
    }

    #[test]
    fn a_parameter_and_a_token_with_a_line_break_are_refused() {
        let mut with_param = profile();
        with_param
            .params
            .insert("org".to_owned(), "acme".to_owned());
        let token = Secret::new("s3cret\nvalue".to_owned());

        let param = settings(&with_param, None).err().unwrap();
        let bad_token = settings(&profile(), Some(&token)).err().unwrap();

        assert!(param.detail.contains("`org`"));
        assert_eq!(bad_token.kind, ConnectErrorKind::InvalidConfiguration);
        assert!(
            !bad_token.detail.contains("s3cret"),
            "no token in a message"
        );
    }

    #[test]
    fn an_ipv6_host_gets_brackets() {
        let mut v6 = profile();
        v6.host = "[::1]".to_owned();

        assert_eq!(settings(&v6, None).unwrap().host, "::1");
        assert_eq!(host_part("::1"), "[::1]");
        assert_eq!(host_part("db.example.com"), "db.example.com");
    }

    #[test]
    fn the_tls_mode_selects_the_transports() {
        assert_eq!(transports(TlsMode::Disable), [Transport::Plain]);
        assert_eq!(
            transports(TlsMode::Prefer),
            [Transport::Tls, Transport::Plain]
        );
        assert_eq!(transports(TlsMode::Require), [Transport::Tls]);
        assert_eq!(transports(TlsMode::VerifyFull), [Transport::VerifiedTls]);
    }

    /// Starts a server that completes the TLS handshake and then closes the
    /// connection. Returns its port, the number of connections that started with
    /// TLS, and the number of connections that started with other bytes.
    async fn tls_server_that_closes() -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        use tokio_rustls::rustls::ServerConfig;
        use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        /// The first byte of a TLS handshake record.
        const TLS_HANDSHAKE: u8 = 0x16;

        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let key = PrivatePkcs8KeyDer::from(certificate.signing_key.serialize_der());
        let provider = tokio_rustls::rustls::crypto::ring::default_provider();
        let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.cert.der().clone()],
                PrivateKeyDer::Pkcs8(key),
            )
            .unwrap();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let with_tls = Arc::new(AtomicUsize::new(0));
        let without_tls = Arc::new(AtomicUsize::new(0));
        let counters = (Arc::clone(&with_tls), Arc::clone(&without_tls));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut first = [0_u8; 1];
                let read = stream.peek(&mut first).await.unwrap_or(0);
                if read == 1 && first[0] == TLS_HANDSHAKE {
                    counters.0.fetch_add(1, Ordering::SeqCst);
                    drop(acceptor.accept(stream).await);
                } else {
                    counters.1.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        (port, with_tls, without_tls)
    }

    #[tokio::test]
    async fn the_token_does_not_go_to_a_plain_connection_after_a_tls_connection() {
        let (port, with_tls, without_tls) = tls_server_that_closes().await;
        let mut profile = profile();
        profile.host = "127.0.0.1".to_owned();
        profile.port = port;
        profile.connect_timeout_secs = 3;
        let token = Secret::new("apiv3_s3cret".to_owned());
        let settings = settings(&profile, Some(&token)).unwrap();

        // `prefer` has a plain connection as its second transport.
        let result = open_with(&settings, transports(TlsMode::Prefer)).await;

        let error = result.err().expect("the server closes each connection");
        assert!(!error.detail.contains("apiv3_s3cret"));
        assert_eq!(with_tls.load(Ordering::SeqCst), 1);
        assert_eq!(
            without_tls.load(Ordering::SeqCst),
            0,
            "no plain connection after the server accepted TLS"
        );
    }

    #[tokio::test]
    async fn prefer_uses_a_plain_connection_only_when_tls_does_not_connect() {
        // A server that closes each connection immediately has no TLS.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&connections);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        let mut profile = profile();
        profile.host = "127.0.0.1".to_owned();
        profile.port = port;
        profile.connect_timeout_secs = 3;
        let settings = settings(&profile, None).unwrap();

        let require = open_with(&settings, transports(TlsMode::Require)).await;
        let after_require = connections.load(Ordering::SeqCst);
        let prefer = open_with(&settings, transports(TlsMode::Prefer)).await;
        let after_prefer = connections.load(Ordering::SeqCst) - after_require;

        assert!(require.is_err(), "`require` has no plain connection");
        assert_eq!(after_require, 1, "`require` tries only TLS");
        // The gRPC library can connect again for the first request of the plain
        // connection. Thus the number can be more than 2.
        assert!(prefer.is_err(), "the server closes each connection");
        assert!(after_prefer >= 2, "TLS first, then a plain connection");
    }

    #[tokio::test]
    async fn a_server_that_accepts_and_does_not_answer_ends_at_the_connection_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
                // The connection stays open, and the server sends nothing.
                open.push(stream);
            }
        });
        let mut profile = profile();
        profile.host = "127.0.0.1".to_owned();
        profile.port = port;
        profile.connect_timeout_secs = 1;
        let settings = settings(&profile, None).unwrap();
        let started = std::time::Instant::now();

        let result = open_with(&settings, transports(TlsMode::Disable)).await;

        let error = result.err().expect("the server does not answer");
        assert_eq!(error.kind, ConnectErrorKind::Timeout, "{error:?}");
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_status_becomes_a_connection_error_with_advice() {
        let token = status_error(&tonic::Status::unauthenticated(""), "sensors");
        let database = status_error(
            &tonic::Status::internal("query error: database not found: nodb"),
            "nodb",
        );
        let other_product = status_error(&tonic::Status::unimplemented("no such service"), "a");

        assert_eq!(token.kind, ConnectErrorKind::Authentication);
        assert!(token.detail.contains("Check the token"));
        assert_eq!(database.kind, ConnectErrorKind::DatabaseNotFound);
        assert!(database.detail.contains("`nodb`"));
        assert!(
            other_product
                .detail
                .contains("does not connect to InfluxDB 1 or 2")
        );
    }
}

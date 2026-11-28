//! Opens a Bolt connection from a connection profile, and maps the failures of a
//! connection.

use crate::bolt::{Bolt, BoltError, Io, Response};
use crate::packstream::{Value, map};
use crate::tls;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::{
    ConnectError, ConnectErrorKind, ConnectionProfile, Secret, ServerInfo, TlsMode,
};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::rustls::pki_types::ServerName;

/// The name that the server sees, for example in its list of connections.
pub const USER_AGENT: &str = concat!("tabloxide-connector-neo4j/", env!("CARGO_PKG_VERSION"));

/// What the connector needs from a profile. It has the password, thus it has no
/// `Debug`.
pub struct Settings {
    pub host: String,
    pub port: u16,
    /// `None` is the default database of the server.
    pub database: Option<String>,
    /// The user and the password. `None` for a server without authentication.
    credentials: Option<(String, Secret)>,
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

/// Reads the settings of a profile.
///
/// # Errors
///
/// Returns an error if the host or a parameter is not valid.
pub fn settings(
    profile: &ConnectionProfile,
    password: Option<&Secret>,
) -> Result<Settings, ConnectError> {
    let host = profile.host.trim().trim_matches(['[', ']']).to_owned();
    if !is_valid_host(&host) {
        return Err(invalid("Enter a host name or an IP address."));
    }
    if let Some(name) = profile.params.keys().next() {
        return Err(invalid(format!(
            "The parameter `{name}` is not supported. The Neo4j connector has no parameters."
        )));
    }
    let database = Some(profile.database.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let user = profile.user.trim();
    let credentials = (!user.is_empty()).then(|| {
        (
            user.to_owned(),
            password
                .cloned()
                .unwrap_or_else(|| Secret::new(String::new())),
        )
    });
    Ok(Settings {
        host,
        port: profile.port,
        database,
        credentials,
        connect_timeout: Duration::from_secs(u64::from(profile.connect_timeout_secs.max(1))),
    })
}

/// The extra data of a statement: the database, if the profile has one.
fn extra(settings: &Settings) -> Vec<(&'static str, Value)> {
    settings
        .database
        .iter()
        .map(|database| ("db", Value::from(database.as_str())))
        .collect()
}

/// Opens the TCP connection, and the TLS session if `config` has a value.
async fn open_stream(
    host: &str,
    port: u16,
    config: Option<Arc<ClientConfig>>,
) -> Result<Box<dyn Io>, BoltError> {
    let stream = TcpStream::connect((host, port)).await?;
    stream.set_nodelay(true)?;
    Ok(match config {
        None => Box::new(stream),
        Some(config) => {
            let name = ServerName::try_from(host.to_owned())
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
            Box::new(TlsConnector::from(config).connect(name, stream).await?)
        }
    })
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

/// Maps a failure of a connection to a connection error with advice.
pub fn connect_error(error: &BoltError, database: Option<&str>) -> ConnectError {
    use std::io::ErrorKind;
    match error {
        BoltError::Io(io) => {
            if cause::<tokio_rustls::rustls::Error>(io).is_some() {
                return ConnectError::new(ConnectErrorKind::Tls, io.to_string());
            }
            let kind = match io.kind() {
                ErrorKind::TimedOut => ConnectErrorKind::Timeout,
                ErrorKind::InvalidData => ConnectErrorKind::Tls,
                _ => ConnectErrorKind::Unreachable,
            };
            ConnectError::new(kind, io.to_string())
        }
        BoltError::Failure(failure) => {
            let code = failure.code.as_str();
            if code.starts_with("Neo.ClientError.Security.") {
                ConnectError::new(ConnectErrorKind::Authentication, failure.message.clone())
            } else if code == "Neo.ClientError.Database.DatabaseNotFound" {
                ConnectError::new(
                    ConnectErrorKind::DatabaseNotFound,
                    format!(
                        "The server has no database `{}`.",
                        database.unwrap_or_default()
                    ),
                )
            } else {
                ConnectError::new(ConnectErrorKind::Other, failure.message.clone())
            }
        }
        BoltError::Version => ConnectError::new(
            ConnectErrorKind::Other,
            format!("{error} Check the port: Bolt uses 7687, not the port of the browser (7474)."),
        ),
        BoltError::Protocol(_) | BoltError::Decode(_) => {
            ConnectError::new(ConnectErrorKind::Other, error.to_string())
        }
    }
}

/// Reads the version from the agent of the server, for example `5.26.0` from
/// `Neo4j/5.26.0`. The text has only the characters of a version.
fn version_of(server: &Value) -> Option<String> {
    let agent = server.get("server")?.as_str()?;
    let version = agent.rsplit('/').next()?.trim_start_matches('v');
    let is_plain = !version.is_empty()
        && version.len() <= 40
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    is_plain.then(|| version.to_owned())
}

/// Runs a statement that reads a few rows, and returns the rows. For the checks of
/// a new connection.
async fn small_query(
    bolt: &mut Bolt,
    statement: &str,
    extra: Vec<(&str, Value)>,
) -> Result<Vec<Vec<Value>>, BoltError> {
    let extra = extra
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    bolt.run(statement, map([]), Value::Map(extra));
    bolt.pull(-1);
    bolt.flush().await?;
    let mut rows = Vec::new();
    let mut failure = None;
    while bolt.pending() > 0 {
        match bolt.read().await? {
            Response::Record(values) => rows.push(values),
            Response::Failure(found) => failure = Some(found),
            Response::Success(_) | Response::Ignored => {}
        }
    }
    match failure {
        Some(found) => {
            bolt.reset().await?;
            Err(BoltError::Failure(found))
        }
        None => Ok(rows),
    }
}

/// The edition of the server, for example `Community`. `None` for a server without
/// the procedure.
async fn edition(bolt: &mut Bolt, settings: &Settings) -> Option<String> {
    let rows = small_query(
        bolt,
        "CALL dbms.components() YIELD edition RETURN edition",
        extra(settings),
    )
    .await
    .ok()?;
    let edition = rows.first()?.first()?.as_str()?;
    let mut letters = edition.chars();
    let first = letters.next()?.to_ascii_uppercase();
    let word = std::iter::once(first).chain(letters).collect::<String>();
    (word.len() <= 20 && word.chars().all(|c| c.is_ascii_alphabetic())).then_some(word)
}

/// Logs on, checks the database, and reads the version.
async fn start(stream: Box<dyn Io>, settings: &Settings) -> Result<(Bolt, ServerInfo), BoltError> {
    let mut bolt = Bolt::handshake(stream).await?;
    let credentials = settings
        .credentials
        .as_ref()
        .map(|(user, password)| (user.as_str(), password.expose()));
    let server = bolt.hello(USER_AGENT, credentials).await?;
    small_query(&mut bolt, "RETURN 1", extra(settings)).await?;
    let version = version_of(&server).unwrap_or_else(|| "version not known".to_owned());
    let version = match edition(&mut bolt, settings).await {
        Some(edition) => format!("{version} {edition}"),
        None => version,
    };
    Ok((bolt, ServerInfo { version }))
}

/// Connects, logs on, checks the database, and reads the server version.
///
/// # Errors
///
/// Returns an error if a setting is not valid, if the server does not answer, or if
/// the server refuses the user or the database.
pub async fn open(
    profile: &ConnectionProfile,
    password: Option<&Secret>,
) -> Result<(Bolt, ServerInfo, Settings), ConnectError> {
    let settings = settings(profile, password)?;
    let (bolt, info) = open_with(&settings, transports(profile.tls_mode)).await?;
    Ok((bolt, info, settings))
}

/// Tries the transports in sequence. Only a failure to connect lets the next
/// transport try. After a connection exists, its answer is final. Thus the password
/// never goes to a plain connection after a server accepted TLS.
async fn open_with(
    settings: &Settings,
    transports: &[Transport],
) -> Result<(Bolt, ServerInfo), ConnectError> {
    let database = settings.database.as_deref();
    let mut last = None;
    for transport in transports {
        let config = match transport {
            Transport::Plain => None,
            Transport::Tls => Some(tls::without_check()),
            Transport::VerifiedTls => Some(tls::with_check()),
        }
        .transpose()
        .map_err(|error| ConnectError::new(ConnectErrorKind::Tls, error.to_string()))?;
        let limit = settings.connect_timeout;
        let opened =
            tokio::time::timeout(limit, open_stream(&settings.host, settings.port, config)).await;
        let stream = match opened {
            Ok(Ok(stream)) => stream,
            Ok(Err(error)) => {
                last = Some(connect_error(&error, database));
                continue;
            }
            Err(_) => {
                last = Some(ConnectError::new(
                    ConnectErrorKind::Timeout,
                    "The server did not answer in the connection timeout.",
                ));
                continue;
            }
        };
        // The connection timeout is also the limit for the first answers.
        return match tokio::time::timeout(limit, start(stream, settings)).await {
            Ok(Ok(started)) => Ok(started),
            Ok(Err(error)) => Err(connect_error(&error, database)),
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
    use crate::bolt::Failure;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tabloxide_core::Engine;

    fn profile() -> ConnectionProfile {
        let mut profile = ConnectionProfile::template();
        profile.engine = Engine::new("neo4j");
        profile.host = "localhost".to_owned();
        profile.port = 7687;
        profile.user = "neo4j".to_owned();
        profile
    }

    #[test]
    fn the_settings_have_the_user_and_an_optional_database() {
        let password = Secret::new("s3cret".to_owned());
        let mut with_database = profile();
        with_database.database = " movies ".to_owned();

        let default = settings(&profile(), Some(&password)).unwrap();
        let named = settings(&with_database, Some(&password)).unwrap();

        assert_eq!(default.database, None);
        assert!(extra(&default).is_empty());
        assert_eq!(named.database.as_deref(), Some("movies"));
        let (user, secret) = default.credentials.unwrap();
        assert_eq!(user, "neo4j");
        assert_eq!(secret.expose(), "s3cret");
    }

    #[test]
    fn a_profile_without_a_user_has_no_authentication() {
        let mut anonymous = profile();
        anonymous.user = String::new();

        assert!(settings(&anonymous, None).unwrap().credentials.is_none());
    }

    #[test]
    fn a_bad_host_and_a_parameter_are_refused() {
        let mut bad_host = profile();
        bad_host.host = "neo4j://localhost".to_owned();
        let mut with_param = profile();
        with_param
            .params
            .insert("routing".to_owned(), "true".to_owned());

        let host = settings(&bad_host, None).err().unwrap();
        let param = settings(&with_param, None).err().unwrap();

        assert_eq!(host.kind, ConnectErrorKind::InvalidConfiguration);
        assert!(param.detail.contains("`routing`"));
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

    #[test]
    fn the_version_comes_from_the_agent_of_the_server() {
        let agent = |text: &str| map([("server", Value::from(text))]);

        assert_eq!(
            version_of(&agent("Neo4j/5.26.34")).as_deref(),
            Some("5.26.34")
        );
        assert_eq!(
            version_of(&agent("Neo4j/v5.11.0")).as_deref(),
            Some("5.11.0")
        );
        assert_eq!(version_of(&agent("Neo4j/<b>")), None);
        assert_eq!(version_of(&map([])), None);
    }

    #[test]
    fn a_failure_becomes_a_connection_error_with_advice() {
        let failure = |code: &str| {
            BoltError::Failure(Failure {
                code: code.to_owned(),
                message: "The client is unauthorized due to authentication failure.".to_owned(),
            })
        };

        let password = connect_error(&failure("Neo.ClientError.Security.Unauthorized"), None);
        let database = connect_error(
            &failure("Neo.ClientError.Database.DatabaseNotFound"),
            Some("movies"),
        );
        let version = connect_error(&BoltError::Version, None);

        assert_eq!(password.kind, ConnectErrorKind::Authentication);
        assert_eq!(database.kind, ConnectErrorKind::DatabaseNotFound);
        assert!(database.detail.contains("`movies`"));
        assert!(version.detail.contains("7687"));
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

        assert!(require.is_err());
        assert_eq!(after_require, 1, "`require` tries only TLS");
        assert!(prefer.is_err());
        assert_eq!(after_prefer, 2, "TLS first, then a plain connection");
    }

    #[tokio::test]
    async fn a_server_that_accepts_and_does_not_answer_ends_at_the_connection_timeout() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((stream, _)) = listener.accept().await {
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

        assert_eq!(result.err().unwrap().kind, ConnectErrorKind::Timeout);
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}

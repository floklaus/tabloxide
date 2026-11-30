//! Opens a MySQL connection from a connection profile, and maps the failures of a
//! connection.

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, DriverError, IoError, Opts, OptsBuilder, SslOpts};
use std::time::Duration;
use tabloxide_core::{
    ConnectError, ConnectErrorKind, ConnectionProfile, Secret, ServerInfo, TlsMode,
};

/// The interval of the TCP keep-alive. It finds a connection that a firewall closed.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// Server error codes of a connection.
const ACCESS_DENIED: u16 = 1045;
const DATABASE_ACCESS_DENIED: u16 = 1044;
const UNKNOWN_DATABASE: u16 = 1049;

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

fn ssl_options(transport: Transport) -> Option<SslOpts> {
    match transport {
        Transport::Plain => None,
        Transport::Tls => Some(
            SslOpts::default()
                .with_danger_accept_invalid_certs(true)
                .with_danger_skip_domain_validation(true),
        ),
        // The roots of the system and the roots of Mozilla. The driver reads a root
        // that is not PEM as DER.
        Transport::VerifiedTls => Some(
            SslOpts::default().with_root_certs(
                rustls_native_certs::load_native_certs()
                    .certs
                    .into_iter()
                    .map(|cert| cert.as_ref().to_vec().into())
                    .collect(),
            ),
        ),
    }
}

/// Reads the options of a profile. `transport` selects the TLS settings.
///
/// # Errors
///
/// Returns an error if the host or a parameter is not valid.
fn options(
    profile: &ConnectionProfile,
    password: Option<&Secret>,
    transport: Transport,
) -> Result<Opts, ConnectError> {
    let host = profile.host.trim().trim_matches(['[', ']']).to_owned();
    let socket = profile
        .socket_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty());
    if host.is_empty() && socket.is_none() {
        return Err(invalid("Enter a host name or an IP address."));
    }
    if profile.user.trim().is_empty() {
        return Err(invalid("Enter the user name."));
    }
    if let Some(name) = profile.params.keys().next() {
        return Err(invalid(format!(
            "The parameter `{name}` is not supported. The MySQL connector has no parameters."
        )));
    }
    let database = profile.database.trim();
    let builder = OptsBuilder::default()
        .ip_or_hostname(host)
        .tcp_port(profile.port)
        .socket(socket)
        // Else the driver changes to the socket of the server for a local host,
        // without the TLS mode of the profile.
        .prefer_socket(false)
        .user(Some(profile.user.trim()))
        .pass(password.map(|secret| secret.expose().to_owned()))
        .db_name((!database.is_empty()).then_some(database))
        // An UPDATE counts the rows that it finds, also when a value does not change.
        // The commit of the grid needs that count.
        .client_found_rows(true)
        .tcp_keepalive(Some(KEEP_ALIVE))
        .ssl_opts(ssl_options(transport));
    Ok(Opts::from(builder))
}

/// Maps a failure of a connection to a connection error with advice.
pub fn connect_error(error: &mysql_async::Error, database: &str) -> ConnectError {
    use std::io::ErrorKind;
    match error {
        mysql_async::Error::Server(server) => match server.code {
            ACCESS_DENIED => ConnectError::new(ConnectErrorKind::Authentication, &server.message),
            DATABASE_ACCESS_DENIED => ConnectError::new(
                ConnectErrorKind::Authentication,
                format!(
                    "The user cannot open the database `{database}`. {}",
                    server.message
                ),
            ),
            UNKNOWN_DATABASE => ConnectError::new(
                ConnectErrorKind::DatabaseNotFound,
                format!("The server has no database `{database}`."),
            ),
            _ => ConnectError::new(ConnectErrorKind::Other, &server.message),
        },
        mysql_async::Error::Io(IoError::Tls(tls)) => {
            ConnectError::new(ConnectErrorKind::Tls, tls.to_string())
        }
        mysql_async::Error::Io(IoError::Io(io)) => {
            let kind = match io.kind() {
                ErrorKind::TimedOut => ConnectErrorKind::Timeout,
                ErrorKind::InvalidData => ConnectErrorKind::Tls,
                _ => ConnectErrorKind::Unreachable,
            };
            ConnectError::new(kind, io.to_string())
        }
        mysql_async::Error::Driver(DriverError::NoClientSslFlagFromServer) => ConnectError::new(
            ConnectErrorKind::Tls,
            "The server does not accept TLS. Select the TLS mode `disable` or `prefer`.",
        ),
        mysql_async::Error::Driver(DriverError::UnknownAuthPlugin { name }) => ConnectError::new(
            ConnectErrorKind::Authentication,
            format!(
                "The server uses the authentication method `{name}`, which the connector does not know."
            ),
        ),
        mysql_async::Error::Driver(DriverError::ConnectionClosed) => ConnectError::new(
            ConnectErrorKind::Unreachable,
            "The server closed the connection. Check the port, and that the server is MySQL or MariaDB.",
        ),
        other => ConnectError::new(ConnectErrorKind::Other, other.to_string()),
    }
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

/// The name and the version of the server, for example `MySQL 8.4.3` or
/// `MariaDB 11.4.2`.
fn version_text(version: &str) -> String {
    match version.find("-MariaDB") {
        Some(end) => format!("MariaDB {}", &version[..end]),
        None if version.to_ascii_lowercase().contains("mariadb") => format!("MariaDB {version}"),
        None => format!("MySQL {version}"),
    }
}

/// An open connection, with the options for a second connection that stops its
/// statements.
pub struct Opened {
    pub conn: Conn,
    pub opts: Opts,
    pub info: ServerInfo,
}

/// Opens a connection with one transport, in the connection timeout.
async fn open_one(opts: Opts, timeout: Duration) -> Result<Conn, mysql_async::Error> {
    match tokio::time::timeout(timeout, Conn::new(opts)).await {
        Ok(result) => result,
        Err(_) => Err(mysql_async::Error::Io(IoError::Io(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "The server did not answer in the connection timeout.",
        )))),
    }
}

/// Opens a second connection with the options of a session. It stops a statement of
/// the session with `KILL QUERY`.
pub async fn open_extra(opts: &Opts, timeout: Duration) -> Result<Conn, mysql_async::Error> {
    open_one(opts.clone(), timeout).await
}

/// Connects, checks the user and the database, and reads the server version.
///
/// # Errors
///
/// Returns an error if a setting is not valid, if the server does not answer, or if
/// the server refuses the user or the database.
pub async fn open(
    profile: &ConnectionProfile,
    password: Option<&Secret>,
) -> Result<Opened, ConnectError> {
    let timeout = Duration::from_secs(u64::from(profile.connect_timeout_secs.max(1)));
    let database = profile.database.trim();
    let mut last = None;
    for transport in transports(profile.tls_mode) {
        let opts = options(profile, password, *transport)?;
        let mut conn = match open_one(opts.clone(), timeout).await {
            Ok(conn) => conn,
            // Only a server without TLS lets `prefer` try a plain connection. After
            // a TLS failure, the password does not go to a plain connection.
            Err(error @ mysql_async::Error::Driver(DriverError::NoClientSslFlagFromServer)) => {
                last = Some(connect_error(&error, database));
                continue;
            }
            Err(error) => return Err(connect_error(&error, database)),
        };
        if profile.read_only {
            conn.query_drop("SET SESSION transaction_read_only = ON")
                .await
                .map_err(|error| connect_error(&error, database))?;
        }
        let version: Option<String> = conn
            .query_first("SELECT @@version")
            .await
            .map_err(|error| connect_error(&error, database))?;
        let info = ServerInfo {
            version: version_text(&version.unwrap_or_default()),
        };
        return Ok(Opened { conn, opts, info });
    }
    Err(last.unwrap_or_else(|| {
        ConnectError::new(ConnectErrorKind::Other, "The connection did not open.")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> ConnectionProfile {
        let mut profile = ConnectionProfile::template();
        profile.engine = tabloxide_core::Engine::new("mysql");
        profile.user = "app".to_owned();
        profile.port = 3306;
        profile
    }

    #[test]
    fn the_version_names_the_product() {
        assert_eq!(version_text("8.4.3"), "MySQL 8.4.3");
        assert_eq!(version_text("11.4.2-MariaDB-ubu2404"), "MariaDB 11.4.2");
        assert_eq!(
            version_text("5.5.5-10.6.18-MariaDB"),
            "MariaDB 5.5.5-10.6.18"
        );
    }

    #[test]
    fn a_profile_needs_a_host_and_a_user_and_no_parameters() {
        let mut empty_host = profile();
        empty_host.host = " ".to_owned();
        assert!(options(&empty_host, None, Transport::Plain).is_err());

        let mut socket = empty_host.clone();
        socket.socket_path = Some("/run/mysqld/mysqld.sock".to_owned());
        assert!(options(&socket, None, Transport::Plain).is_ok());

        let mut no_user = profile();
        no_user.user = String::new();
        assert!(options(&no_user, None, Transport::Plain).is_err());

        let mut parameter = profile();
        parameter
            .params
            .insert("charset".to_owned(), "latin1".to_owned());
        let error = options(&parameter, None, Transport::Plain).unwrap_err();
        assert!(error.detail.contains("charset"));
    }

    #[test]
    fn an_empty_database_opens_no_database() {
        let opts = options(&profile(), None, Transport::Plain).unwrap();
        assert_eq!(opts.db_name(), None);
        assert!(opts.client_found_rows());
        assert!(opts.ssl_opts().is_none());

        let tls = options(&profile(), None, Transport::Tls).unwrap();
        assert!(tls.ssl_opts().is_some());
    }

    #[test]
    fn prefer_tries_tls_first() {
        assert_eq!(
            transports(TlsMode::Prefer),
            &[Transport::Tls, Transport::Plain]
        );
        assert_eq!(transports(TlsMode::VerifyFull), &[Transport::VerifiedTls]);
    }
}

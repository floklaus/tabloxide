//! Opens a SQL Server connection from a connection profile, and maps the failures of
//! a connection.

use std::time::Duration;
use tabloxide_core::{
    ConnectError, ConnectErrorKind, ConnectionProfile, Secret, ServerInfo, TlsMode,
};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

/// The client of one connection.
pub type Conn = Client<Compat<TcpStream>>;

/// Server error codes of a connection.
const LOGIN_FAILED: u32 = 18456;
const CANNOT_OPEN_DATABASE: u32 = 4060;

/// The number of redirections that a connection follows, for example in Azure SQL.
const MAX_ROUTES: usize = 2;

/// How the connector uses TLS for one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    /// No encryption.
    Plain,
    /// TLS if the server has it, without a check of the certificate.
    OptionalTls,
    /// TLS without a check of the certificate.
    Tls,
    /// TLS with a check of the certificate chain and of the host name.
    VerifiedTls,
}

fn invalid(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::InvalidConfiguration, message)
}

/// The settings of a profile. It has the password, thus it has no `Debug`.
#[derive(Clone)]
pub struct Settings {
    host: String,
    port: u16,
    database: String,
    user: String,
    password: String,
    read_only: bool,
    timeout: Duration,
}

impl Settings {
    /// Reads the settings of a profile.
    ///
    /// # Errors
    ///
    /// Returns an error if the host, the user, or a parameter is not valid.
    pub fn of(
        profile: &ConnectionProfile,
        password: Option<&Secret>,
    ) -> Result<Self, ConnectError> {
        let host = profile.host.trim().trim_matches(['[', ']']).to_owned();
        if host.is_empty() {
            return Err(invalid("Enter a host name or an IP address."));
        }
        if host.contains('\\') {
            return Err(invalid(
                "A named instance (host\\instance) needs the SQL Server Browser, which the \
                 connector does not use. Enter the host and the port of the instance.",
            ));
        }
        if profile.user.trim().is_empty() {
            return Err(invalid("Enter the login name."));
        }
        if let Some(name) = profile.params.keys().next() {
            return Err(invalid(format!(
                "The parameter `{name}` is not supported. The SQL Server connector has no parameters."
            )));
        }
        Ok(Self {
            host,
            port: profile.port,
            database: profile.database.trim().to_owned(),
            user: profile.user.trim().to_owned(),
            password: password
                .map(|secret| secret.expose().to_owned())
                .unwrap_or_default(),
            read_only: profile.read_only,
            timeout: Duration::from_secs(u64::from(profile.connect_timeout_secs.max(1))),
        })
    }

    fn config(&self, host: &str, port: u16, transport: Transport) -> Config {
        let mut config = Config::new();
        config.host(host);
        config.port(port);
        if !self.database.is_empty() {
            config.database(&self.database);
        }
        config.application_name("Tabloxide");
        config.authentication(AuthMethod::sql_server(&self.user, &self.password));
        // A read-only profile asks for a readable secondary replica.
        config.readonly(self.read_only);
        match transport {
            Transport::Plain => config.encryption(EncryptionLevel::NotSupported),
            Transport::OptionalTls => {
                config.encryption(EncryptionLevel::On);
                config.trust_cert();
            }
            Transport::Tls => {
                config.encryption(EncryptionLevel::Required);
                config.trust_cert();
            }
            Transport::VerifiedTls => config.encryption(EncryptionLevel::Required),
        }
        config
    }
}

/// Maps a failure of a connection to a connection error with advice.
pub fn connect_error(error: &tiberius::error::Error, database: &str) -> ConnectError {
    use tiberius::error::{Error, IoErrorKind};
    match error {
        Error::Server(token) => match token.code() {
            LOGIN_FAILED => ConnectError::new(ConnectErrorKind::Authentication, token.message()),
            CANNOT_OPEN_DATABASE => ConnectError::new(
                ConnectErrorKind::DatabaseNotFound,
                format!(
                    "The server has no database `{database}`, or the login cannot open it. {}",
                    token.message()
                ),
            ),
            _ => ConnectError::new(ConnectErrorKind::Other, token.message()),
        },
        Error::Tls(message) => ConnectError::new(ConnectErrorKind::Tls, message),
        Error::Io { kind, message } => {
            let kind = match kind {
                IoErrorKind::TimedOut => ConnectErrorKind::Timeout,
                IoErrorKind::InvalidData => ConnectErrorKind::Tls,
                _ => ConnectErrorKind::Unreachable,
            };
            ConnectError::new(kind, message)
        }
        Error::Protocol(message) => ConnectError::new(
            ConnectErrorKind::Other,
            format!("The server did not answer as SQL Server does. Check the port. {message}"),
        ),
        other => ConnectError::new(ConnectErrorKind::Other, other.to_string()),
    }
}

/// The transports to try for a TLS mode, in sequence.
fn transports(mode: TlsMode) -> &'static [Transport] {
    match mode {
        TlsMode::Disable => &[Transport::Plain],
        TlsMode::Prefer => &[Transport::OptionalTls],
        TlsMode::Require => &[Transport::Tls],
        TlsMode::VerifyFull => &[Transport::VerifiedTls],
    }
}

fn timed_out(message: &str) -> tiberius::error::Error {
    tiberius::error::Error::Io {
        kind: tiberius::error::IoErrorKind::TimedOut,
        message: message.to_owned(),
    }
}

/// Opens a connection with one transport, in the connection timeout. A redirection
/// of the server, for example in Azure SQL, opens the new address.
async fn open_one(
    settings: &Settings,
    transport: Transport,
) -> Result<Conn, tiberius::error::Error> {
    let mut host = settings.host.clone();
    let mut port = settings.port;
    for _ in 0..=MAX_ROUTES {
        let config = settings.config(&host, port, transport);
        let opened = tokio::time::timeout(settings.timeout, async {
            let tcp = TcpStream::connect((host.as_str(), port)).await?;
            tcp.set_nodelay(true)?;
            Client::connect(config, tcp.compat_write()).await
        })
        .await
        .unwrap_or_else(|_| {
            Err(timed_out(
                "The server did not answer in the connection timeout.",
            ))
        });
        match opened {
            Err(tiberius::error::Error::Routing {
                host: next,
                port: next_port,
            }) => {
                host = next;
                port = next_port;
            }
            other => return other,
        }
    }
    Err(tiberius::error::Error::Protocol(
        "The server sent the connection to a new address too many times.".into(),
    ))
}

/// The product, the version, and the edition of the server.
async fn version(conn: &mut Conn) -> String {
    let row = async {
        conn.simple_query(
            "SELECT CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(128)), \
             CAST(SERVERPROPERTY('EngineEdition') AS int), @@VERSION",
        )
        .await?
        .into_row()
        .await
    }
    .await
    .ok()
    .flatten();
    let Some(row) = row else {
        return "SQL Server".to_owned();
    };
    let number: &str = row.get(0).unwrap_or_default();
    let edition: i32 = row.get(1).unwrap_or_default();
    let banner: &str = row.get(2).unwrap_or_default();
    version_text(number, edition, banner)
}

/// For example `SQL Server 2022 16.0.4325.4` or `Azure SQL Database 12.0.2000.8`.
fn version_text(number: &str, edition: i32, banner: &str) -> String {
    let product = match edition {
        5 => "Azure SQL Database".to_owned(),
        8 => "Azure SQL Managed Instance".to_owned(),
        _ => banner
            .strip_prefix("Microsoft ")
            .and_then(|rest| {
                let mut words = rest.split_whitespace();
                let (sql, server, year) = (words.next()?, words.next()?, words.next()?);
                (sql == "SQL" && server == "Server" && year.chars().all(|c| c.is_ascii_digit()))
                    .then(|| format!("SQL Server {year}"))
            })
            .unwrap_or_else(|| "SQL Server".to_owned()),
    };
    if number.is_empty() {
        product
    } else {
        format!("{product} {number}")
    }
}

/// An open connection, with the settings for a new connection.
pub struct Opened {
    pub conn: Conn,
    pub info: ServerInfo,
}

/// Connects, checks the login and the database, and reads the server version.
///
/// # Errors
///
/// Returns an error if a setting is not valid, if the server does not answer, or if
/// the server refuses the login or the database.
pub async fn open(
    profile: &ConnectionProfile,
    password: Option<&Secret>,
) -> Result<Opened, ConnectError> {
    let settings = Settings::of(profile, password)?;
    let mut last = None;
    for transport in transports(profile.tls_mode) {
        match open_one(&settings, *transport).await {
            Ok(mut conn) => {
                let info = ServerInfo {
                    version: version(&mut conn).await,
                };
                return Ok(Opened { conn, info });
            }
            Err(error) => last = Some(connect_error(&error, &settings.database)),
        }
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
        profile.engine = tabloxide_core::Engine::new("sqlserver");
        profile.user = "sa".to_owned();
        profile.port = 1433;
        profile
    }

    #[test]
    fn the_version_names_the_product() {
        let banner = "Microsoft SQL Server 2022 (RTM-CU28) (KB5125472) - 16.0.4325.4 (X64)";
        assert_eq!(
            version_text("16.0.4325.4", 3, banner),
            "SQL Server 2022 16.0.4325.4"
        );
        assert_eq!(
            version_text("12.0.2000.8", 5, "Microsoft SQL Azure (RTM) - 12.0.2000.8"),
            "Azure SQL Database 12.0.2000.8"
        );
        assert_eq!(version_text("", 0, "something"), "SQL Server");
    }

    #[test]
    fn a_profile_needs_a_host_a_login_and_no_parameters() {
        let mut named = profile();
        named.host = "server\\SQLEXPRESS".to_owned();
        assert!(Settings::of(&named, None).is_err());

        let mut no_user = profile();
        no_user.user = String::new();
        assert!(Settings::of(&no_user, None).is_err());

        let mut parameter = profile();
        parameter
            .params
            .insert("encrypt".to_owned(), "true".to_owned());
        let error = Settings::of(&parameter, None).err().unwrap();
        assert!(error.detail.contains("encrypt"));

        assert!(Settings::of(&profile(), None).is_ok());
    }

    #[test]
    fn each_tls_mode_has_one_transport() {
        assert_eq!(transports(TlsMode::Disable), &[Transport::Plain]);
        assert_eq!(transports(TlsMode::Prefer), &[Transport::OptionalTls]);
        assert_eq!(transports(TlsMode::VerifyFull), &[Transport::VerifiedTls]);
    }
}

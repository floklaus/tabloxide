//! The InfluxDB 3 connector of Tabloxide. Section 11 of `docs/Connector Design.md`
//! gives the design.
//!
//! The user writes SQL. The connector sends each statement to the server with Arrow
//! Flight, the query interface of each InfluxDB 3 product, and reads the rows in
//! batches. The SQL of InfluxDB 3 only reads data. Thus the connector writes nothing.
//!
//! The connector does not connect to InfluxDB 1 or 2. They have other query
//! languages (InfluxQL and Flux) and no Arrow Flight.

mod catalog;
mod client;
mod connect;
mod edit;
mod explain;
mod session;
mod tls;
mod value;

use async_trait::async_trait;
use session::InfluxSession;
use std::path::Path;
use tabloxide_core::{
    Capabilities, ConnectError, ConnectionProfile, DbAdapter, Engine, EngineInfo, QueryLanguage,
    Secret, ServerInfo, Session,
};

/// The default port of InfluxDB 3 Core and InfluxDB 3 Enterprise.
pub const DEFAULT_PORT: u16 = 8181;

/// The InfluxDB 3 engine.
#[derive(Debug, Default)]
pub struct InfluxAdapter;

#[async_trait]
impl DbAdapter for InfluxAdapter {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            engine: Engine::new("influxdb"),
            display_name: "InfluxDB 3".to_owned(),
            language: QueryLanguage::Sql,
            default_port: Some(DEFAULT_PORT),
            capabilities: Capabilities {
                cancel: true,
                unix_socket: false,
                file_database: false,
                explain_plan: true,
                row_edit: true,
                measured_plan: true,
            },
        }
    }

    /// The password of the profile is the token of the database.
    async fn test_connection(
        &self,
        profile: &ConnectionProfile,
        password: Option<&Secret>,
        _workspace_root: &Path,
    ) -> Result<ServerInfo, ConnectError> {
        let (_client, info) = connect::open(profile, password).await?;
        Ok(info)
    }

    async fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&Secret>,
        _workspace_root: &Path,
    ) -> Result<Box<dyn Session>, ConnectError> {
        let (client, info) = connect::open(profile, password).await?;
        Ok(Box::new(InfluxSession::new(
            client,
            info,
            profile.read_only,
            profile.query_timeout_secs,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_data_is_the_same_as_in_the_manifest() {
        let manifest = include_str!("../connector.toml");
        let info = InfluxAdapter.info();

        assert!(manifest.contains(&format!("engine = \"{}\"", info.engine)));
        assert!(manifest.contains(&format!("display_name = \"{}\"", info.display_name)));
        assert!(manifest.contains(&format!("language = \"{}\"", info.language.name())));
        assert!(manifest.contains(&format!("default_port = {DEFAULT_PORT}")));
        assert!(manifest.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
    }
}

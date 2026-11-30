//! The Neo4j connector of Tabloxide. Section 12 of `docs/Connector Design.md` gives
//! the design.
//!
//! The user writes Cypher. The connector talks to the server with Bolt 5, the binary
//! protocol of Neo4j, and reads the rows in parts. Each statement is a transaction of
//! its own, and a commit of the grid changes is one transaction. A node, a relationship, and a path are JSON in their cells, so that the
//! graph view of Tabloxide can draw them.

mod bolt;
mod catalog;
mod commit;
mod connect;
mod edit;
mod edit_check;
mod explain;
mod packstream;
mod session;
mod tls;
mod value;

use async_trait::async_trait;
use session::Neo4jSession;
use std::path::Path;
use tabloxide_core::{
    Capabilities, ConnectError, ConnectionProfile, DbAdapter, Engine, EngineInfo, QueryLanguage,
    Secret, ServerInfo, Session,
};

/// The default port of the Bolt protocol.
pub const DEFAULT_PORT: u16 = 7687;

/// The Neo4j engine.
#[derive(Debug, Default)]
pub struct Neo4jAdapter;

#[async_trait]
impl DbAdapter for Neo4jAdapter {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            engine: Engine::new("neo4j"),
            display_name: "Neo4j".to_owned(),
            language: QueryLanguage::Cypher,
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

    async fn test_connection(
        &self,
        profile: &ConnectionProfile,
        password: Option<&Secret>,
        _workspace_root: &Path,
    ) -> Result<ServerInfo, ConnectError> {
        let (mut bolt, info, _) = connect::open(profile, password).await?;
        bolt.goodbye().await;
        Ok(info)
    }

    async fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&Secret>,
        _workspace_root: &Path,
    ) -> Result<Box<dyn Session>, ConnectError> {
        let (bolt, info, settings) = connect::open(profile, password).await?;
        Ok(Box::new(Neo4jSession::new(
            bolt,
            info,
            settings.database,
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
        let info = Neo4jAdapter.info();

        assert!(manifest.contains(&format!("engine = \"{}\"", info.engine)));
        assert!(manifest.contains(&format!("display_name = \"{}\"", info.display_name)));
        assert!(manifest.contains(&format!("language = \"{}\"", info.language.name())));
        assert!(manifest.contains(&format!("default_port = {DEFAULT_PORT}")));
        assert!(manifest.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
    }
}

//! The Microsoft SQL Server connector of Tabloxide.
//!
//! The user writes T-SQL. One task owns the connection, because a result stream of
//! the driver borrows the connection while the user reads its pages. A cancel and
//! the query timeout send the TDS Attention signal, which stops the request on the
//! server.

mod catalog;
mod connect;
mod edit;
mod explain;
mod session;
mod value;
mod worker;

use async_trait::async_trait;
use session::SqlServerSession;
use std::path::Path;
use tabloxide_core::{
    Capabilities, ConnectError, ConnectionProfile, DbAdapter, Engine, EngineInfo, QueryLanguage,
    Secret, ServerInfo, Session,
};

/// The default port of SQL Server.
pub const DEFAULT_PORT: u16 = 1433;

/// The SQL Server engine.
#[derive(Debug, Default)]
pub struct SqlServerAdapter;

#[async_trait]
impl DbAdapter for SqlServerAdapter {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            engine: Engine::new("sqlserver"),
            display_name: "SQL Server".to_owned(),
            language: QueryLanguage::SqlTsql,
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
        let opened = connect::open(profile, password).await?;
        let _ = opened.conn.close().await;
        Ok(opened.info)
    }

    async fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&Secret>,
        _workspace_root: &Path,
    ) -> Result<Box<dyn Session>, ConnectError> {
        let opened = connect::open(profile, password).await?;
        let jobs = worker::spawn(opened.conn);
        Ok(Box::new(SqlServerSession::new(
            jobs,
            opened.info,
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
        let info = SqlServerAdapter.info();

        assert!(manifest.contains(&format!("engine = \"{}\"", info.engine)));
        assert!(manifest.contains(&format!("display_name = \"{}\"", info.display_name)));
        assert!(manifest.contains(&format!("language = \"{}\"", info.language.name())));
        assert!(manifest.contains(&format!("default_port = {DEFAULT_PORT}")));
        assert!(manifest.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
    }
}

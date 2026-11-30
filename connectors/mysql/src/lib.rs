//! The MySQL connector of Tabloxide. It also connects to MariaDB.
//!
//! The user writes the SQL of MySQL. One task owns the connection, because a result
//! of the driver borrows the connection while the user reads its pages. A statement
//! stops with `KILL QUERY` from a second connection.

mod catalog;
mod connect;
mod edit;
mod explain;
mod session;
mod value;
mod worker;

use async_trait::async_trait;
use session::MysqlSession;
use std::path::Path;
use tabloxide_core::{
    Capabilities, ConnectError, ConnectionProfile, DbAdapter, Engine, EngineInfo, QueryLanguage,
    Secret, ServerInfo, Session,
};

/// The default port of MySQL and MariaDB.
pub const DEFAULT_PORT: u16 = 3306;

/// The MySQL engine.
#[derive(Debug, Default)]
pub struct MysqlAdapter;

#[async_trait]
impl DbAdapter for MysqlAdapter {
    fn info(&self) -> EngineInfo {
        EngineInfo {
            engine: Engine::new("mysql"),
            display_name: "MySQL".to_owned(),
            language: QueryLanguage::SqlMysql,
            default_port: Some(DEFAULT_PORT),
            capabilities: Capabilities {
                cancel: true,
                unix_socket: true,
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
        let _ = opened.conn.disconnect().await;
        Ok(opened.info)
    }

    async fn connect(
        &self,
        profile: &ConnectionProfile,
        password: Option<&Secret>,
        _workspace_root: &Path,
    ) -> Result<Box<dyn Session>, ConnectError> {
        let opened = connect::open(profile, password).await?;
        let stopper = worker::Stopper::new(opened.opts, opened.conn.id());
        let jobs = worker::spawn(opened.conn);
        Ok(Box::new(MysqlSession::new(
            jobs,
            opened.info,
            stopper,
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
        let info = MysqlAdapter.info();

        assert!(manifest.contains(&format!("engine = \"{}\"", info.engine)));
        assert!(manifest.contains(&format!("display_name = \"{}\"", info.display_name)));
        assert!(manifest.contains(&format!("language = \"{}\"", info.language.name())));
        assert!(manifest.contains(&format!("default_port = {DEFAULT_PORT}")));
        assert!(manifest.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
    }
}

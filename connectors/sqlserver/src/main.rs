//! The program of the SQL Server connector. Tabloxide starts it. Refer to
//! `tabloxide_connector_sdk::serve` for the start and stop rules.

use std::sync::Arc;
use tabloxide_connector_sqlserver::SqlServerAdapter;

#[tokio::main]
async fn main() -> Result<(), tabloxide_connector_sdk::ServeError> {
    tabloxide_connector_sdk::serve(Arc::new(SqlServerAdapter), env!("CARGO_PKG_VERSION")).await
}

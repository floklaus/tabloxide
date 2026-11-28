//! The program of the Neo4j connector. Tabloxide starts it. Refer to
//! `tabloxide_connector_sdk::serve` for the start and stop rules.

use std::sync::Arc;
use tabloxide_connector_neo4j::Neo4jAdapter;

#[tokio::main]
async fn main() -> Result<(), tabloxide_connector_sdk::ServeError> {
    tabloxide_connector_sdk::serve(Arc::new(Neo4jAdapter), env!("CARGO_PKG_VERSION")).await
}

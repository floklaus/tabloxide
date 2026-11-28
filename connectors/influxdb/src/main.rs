//! The program of the InfluxDB 3 connector. Tabloxide starts it. Refer to
//! `tabloxide_connector_sdk::serve` for the start and stop rules.

use std::sync::Arc;
use tabloxide_connector_influxdb::InfluxAdapter;

#[tokio::main]
async fn main() -> Result<(), tabloxide_connector_sdk::ServeError> {
    tabloxide_connector_sdk::serve(Arc::new(InfluxAdapter), env!("CARGO_PKG_VERSION")).await
}

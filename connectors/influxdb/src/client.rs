//! The requests to an InfluxDB 3 server: SQL through Arrow Flight, and the version
//! through the HTTP interface of the same port.

use crate::connect::Settings;
use arrow_array::RecordBatch;
use arrow_flight::Ticket;
use arrow_flight::decode::FlightRecordBatchStream;
use arrow_flight::error::FlightError;
use arrow_flight::flight_service_client::FlightServiceClient;
use futures_util::{StreamExt, TryStreamExt};
use http_body_util::BodyExt;
use std::time::Duration;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::transport::Channel;
use tower::ServiceExt;

/// The largest gRPC message that the connector reads. One message has one batch of
/// rows. The default of the gRPC library (4 MB) is too small for a batch of wide rows.
const MAX_MESSAGE_BYTES: usize = 128 * 1024 * 1024;

/// The largest answer of `/ping` that the connector reads.
const MAX_PING_BYTES: usize = 64 * 1024;

/// The version text when the server does not tell its version. The user sees it
/// after the engine name: "InfluxDB 3 version not known".
const UNKNOWN_VERSION: &str = "version not known";

/// One connection to a server, for one database. A clone uses the same connection.
#[derive(Clone)]
pub struct Client {
    channel: Channel,
    flight: FlightServiceClient<Channel>,
    database: String,
    authorization: Option<MetadataValue<Ascii>>,
}

impl Client {
    pub fn new(channel: Channel, settings: &Settings) -> Self {
        let flight =
            FlightServiceClient::new(channel.clone()).max_decoding_message_size(MAX_MESSAGE_BYTES);
        Self {
            channel,
            flight,
            database: settings.database.clone(),
            authorization: settings.authorization.clone(),
        }
    }

    /// The ticket of a query, in the form of the InfluxDB 3 client libraries.
    fn ticket(&self, sql: &str) -> Ticket {
        let ticket = serde_json::json!({
            "database": self.database,
            "sql_query": sql,
            "query_type": "sql",
        });
        Ticket::new(ticket.to_string())
    }

    /// Starts one statement. The server sends the rows only while the caller reads
    /// the stream.
    ///
    /// # Errors
    ///
    /// Returns the status of the server if it refuses the request.
    pub async fn query(&self, sql: &str) -> Result<FlightRecordBatchStream, tonic::Status> {
        let mut request = tonic::Request::new(self.ticket(sql));
        if let Some(authorization) = &self.authorization {
            request
                .metadata_mut()
                .insert("authorization", authorization.clone());
        }
        let response = self.flight.clone().do_get(request).await?;
        let data = response
            .into_inner()
            .map_err(|status| FlightError::Tonic(Box::new(status)));
        Ok(FlightRecordBatchStream::new_from_flight_data(data))
    }

    /// Runs a statement of the connector itself and reads all its rows. Use it only
    /// for a small result, for example a catalog query.
    ///
    /// # Errors
    ///
    /// Returns an error if the server refuses the statement or the stream fails.
    pub async fn collect(&self, sql: &str) -> Result<Vec<RecordBatch>, FlightError> {
        let stream = self
            .query(sql)
            .await
            .map_err(|status| FlightError::Tonic(Box::new(status)))?;
        stream.try_collect().await
    }

    /// Checks that the server answers a query for the database with the token.
    ///
    /// # Errors
    ///
    /// Returns the status of the server.
    pub async fn check(&self) -> Result<(), tonic::Status> {
        let mut stream = self.query("SELECT 1").await?;
        while let Some(batch) = stream.next().await {
            batch.map_err(status_of)?;
        }
        Ok(())
    }

    /// Reads the product and the version, for example `Core 3.8.0`. The user sees the
    /// text after the engine name: "InfluxDB 3 Core 3.8.0". A server without `/ping`,
    /// or one that refuses it, gives a text that says so.
    pub async fn version(&self, limit: Duration) -> String {
        tokio::time::timeout(limit, self.ping())
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| UNKNOWN_VERSION.to_owned())
    }

    async fn ping(&self) -> Option<String> {
        let mut request = http::Request::get("/ping");
        if let Some(authorization) = &self.authorization {
            // The value keeps the mark that hides it in a debug output.
            let mut value = http::HeaderValue::from_bytes(authorization.as_bytes()).ok()?;
            value.set_sensitive(true);
            request = request.header(http::header::AUTHORIZATION, value);
        }
        let request = request.body(tonic::body::Body::empty()).ok()?;
        let response = self.channel.clone().oneshot(request).await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let build = response
            .headers()
            .get("x-influxdb-build")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let header_version = response
            .headers()
            .get("x-influxdb-version")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = http_body_util::Limited::new(response.into_body(), MAX_PING_BYTES)
            .collect()
            .await
            .ok()?
            .to_bytes();
        let json: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
        let body_version = json
            .as_ref()
            .and_then(|json| json.get("version"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        version_text(body_version.or(header_version)?, build)
    }
}

/// The answer of the server to a write that it refused.
#[derive(Debug)]
pub enum WriteError {
    /// The request did not complete, for example because the connection closed.
    Connection(String),
    /// The server refused the lines. The body has the cause.
    Refused { status: u16, body: String },
}

/// The largest answer of a refused write that the connector reads.
const MAX_WRITE_ANSWER_BYTES: usize = 256 * 1024;

/// Encodes a text for a query parameter of a URL.
fn url_encoded(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

impl Client {
    /// Writes lines of the line protocol with times in nanoseconds. With
    /// `accept_partial=false`, the server writes all lines or no line.
    ///
    /// # Errors
    ///
    /// Returns the cause if the request fails or the server refuses the lines.
    pub async fn write_lines(&self, lines: String) -> Result<(), WriteError> {
        let path = format!(
            "/api/v3/write_lp?db={}&precision=nanosecond&accept_partial=false",
            url_encoded(&self.database)
        );
        let mut request = http::Request::post(path)
            .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8");
        if let Some(authorization) = &self.authorization {
            let mut value = http::HeaderValue::from_bytes(authorization.as_bytes())
                .map_err(|error| WriteError::Connection(error.to_string()))?;
            value.set_sensitive(true);
            request = request.header(http::header::AUTHORIZATION, value);
        }
        let request = request
            .body(tonic::body::Body::new(http_body_util::Full::new(
                bytes::Bytes::from(lines),
            )))
            .map_err(|error| WriteError::Connection(error.to_string()))?;
        let response = self
            .channel
            .clone()
            .oneshot(request)
            .await
            .map_err(|error| WriteError::Connection(error.to_string()))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = http_body_util::Limited::new(response.into_body(), MAX_WRITE_ANSWER_BYTES)
            .collect()
            .await
            .map(|collected| String::from_utf8_lossy(&collected.to_bytes()).into_owned())
            .unwrap_or_default();
        Err(WriteError::Refused {
            status: status.as_u16(),
            body,
        })
    }
}

/// Writes the product and the version, for example `Core 3.8.0`. The text has only
/// the characters of a version, because it comes from the server.
fn version_text(version: String, build: Option<String>) -> Option<String> {
    let is_plain = |text: &str| {
        !text.is_empty()
            && text.len() <= 40
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
    };
    if !is_plain(&version) {
        return None;
    }
    Some(match build.filter(|build| is_plain(build)) {
        Some(build) => format!("{build} {version}"),
        None => version,
    })
}

/// The gRPC status of a stream failure. A failure of a different kind becomes a
/// status with its text.
pub fn status_of(error: FlightError) -> tonic::Status {
    match error {
        FlightError::Tonic(status) => *status,
        other => tonic::Status::internal(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_text_has_the_version_and_the_product() {
        let text = |version: &str, build: Option<&str>| {
            version_text(version.to_owned(), build.map(str::to_owned))
        };

        assert_eq!(text("3.8.0", Some("Core")).as_deref(), Some("Core 3.8.0"));
        assert_eq!(text("3.8.0", None).as_deref(), Some("3.8.0"));
        assert_eq!(text("3.8.0", Some("<b>")).as_deref(), Some("3.8.0"));
        assert_eq!(text("<script>", Some("Core")), None);
        assert_eq!(text("", None), None);
    }

    #[test]
    fn a_database_name_is_encoded_for_the_url() {
        assert_eq!(url_encoded("sensors"), "sensors");
        assert_eq!(url_encoded("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    }
}

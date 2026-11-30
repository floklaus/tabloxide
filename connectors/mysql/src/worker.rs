//! The task that owns the MySQL connection. A result of the driver borrows the
//! connection while the user reads its pages. Thus one task keeps the connection, and
//! the session sends it jobs.
//!
//! A statement stops with `KILL QUERY` from a second connection, because the
//! protocol has no cancel message.

use crate::connect;
use futures_util::future::BoxFuture;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Opts};
use std::sync::Mutex;
use std::time::Duration;
use tabloxide_core::{QueryError, QueryErrorKind};
use tokio::sync::{mpsc, oneshot};

/// One job of the connection task. It has the connection until its future completes.
pub type Job = Box<dyn for<'c> FnOnce(&'c mut Conn) -> BoxFuture<'c, ()> + Send>;

/// The longest time to open the second connection that stops a statement.
const STOP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Server error codes of a statement that stopped.
const QUERY_INTERRUPTED: u16 = 1317;
const MAX_EXECUTION_TIME_EXCEEDED: u16 = 3024;
/// MariaDB: `KILL QUERY` of a statement.
const MARIADB_STATEMENT_KILLED: u16 = 1927;

/// Why the session stopped the active statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Cancel,
    Timeout,
}

pub fn cancelled() -> QueryError {
    QueryError::new(QueryErrorKind::Cancelled, "The statement was cancelled.")
}

pub fn timed_out() -> QueryError {
    QueryError::new(
        QueryErrorKind::Timeout,
        "The statement did not end in the query timeout of the connection.",
    )
}

pub fn connection_lost(detail: Option<String>) -> QueryError {
    QueryError {
        detail,
        ..QueryError::new(
            QueryErrorKind::ConnectionLost,
            "The connection to the server is lost.",
        )
    }
}

/// Stops the active statement of one connection.
pub struct Stopper {
    opts: Opts,
    connection_id: u32,
    reason: Mutex<Option<StopReason>>,
}

impl Stopper {
    pub fn new(opts: Opts, connection_id: u32) -> Self {
        Self {
            opts,
            connection_id,
            reason: Mutex::new(None),
        }
    }

    fn set_reason(&self, reason: Option<StopReason>) {
        if let Ok(mut current) = self.reason.lock() {
            *current = reason;
        }
    }

    /// The reason of the last stop of the active statement.
    pub fn reason(&self) -> Option<StopReason> {
        self.reason.lock().ok().and_then(|reason| *reason)
    }

    /// Forgets an old stop before a new statement starts.
    pub fn reset(&self) {
        self.set_reason(None);
    }

    /// Stops the active statement of the connection.
    ///
    /// # Errors
    ///
    /// Returns an error if the second connection does not open, or if the server
    /// refuses `KILL QUERY`.
    pub async fn stop(&self, reason: StopReason) -> Result<(), QueryError> {
        self.set_reason(Some(reason));
        let to_error = |error: mysql_async::Error| {
            QueryError::new(
                QueryErrorKind::Other,
                format!("The statement could not be stopped: {error}"),
            )
        };
        let mut extra = connect::open_extra(&self.opts, STOP_CONNECT_TIMEOUT)
            .await
            .map_err(to_error)?;
        let result = extra
            .query_drop(format!("KILL QUERY {}", self.connection_id))
            .await
            .map_err(to_error);
        let _ = extra.disconnect().await;
        result
    }

    /// Maps a failure of a statement to a query error. A statement that stopped
    /// because of a cancel or the query timeout gets that kind.
    pub fn query_error(&self, error: &mysql_async::Error, statement: &str) -> QueryError {
        match error {
            mysql_async::Error::Server(server)
                if matches!(
                    server.code,
                    QUERY_INTERRUPTED | MAX_EXECUTION_TIME_EXCEEDED | MARIADB_STATEMENT_KILLED
                ) =>
            {
                match self.reason() {
                    Some(StopReason::Timeout) => timed_out(),
                    Some(StopReason::Cancel) => cancelled(),
                    None => server_error(server, statement),
                }
            }
            mysql_async::Error::Server(server) => server_error(server, statement),
            mysql_async::Error::Io(io) => connection_lost(Some(io.to_string())),
            mysql_async::Error::Driver(driver) if error.is_fatal() => {
                connection_lost(Some(driver.to_string()))
            }
            other => QueryError::new(QueryErrorKind::Other, other.to_string()),
        }
    }
}

/// The error of the server for a statement, with its position if the server names
/// the text near the error.
fn server_error(server: &mysql_async::ServerError, statement: &str) -> QueryError {
    QueryError {
        code: Some(server.state.clone()),
        position: syntax_position(&server.message, statement),
        detail: Some(format!("MySQL error {}", server.code)),
        ..QueryError::new(QueryErrorKind::Database, server.message.clone())
    }
}

/// Reads the position of a syntax error. MySQL writes
/// `... near 'text' at line 2`. The position is the first character of `text` on
/// that line, in characters, from 1.
pub fn syntax_position(message: &str, statement: &str) -> Option<u32> {
    let start = message.find("near '")? + "near '".len();
    let end = message.rfind("' at line ")?;
    if end < start {
        return None;
    }
    let near = &message[start..end];
    let line: usize = message[end + "' at line ".len()..].trim().parse().ok()?;
    let line_start = statement
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum::<usize>();
    let rest = statement.get(line_start..)?;
    // The server cuts the text after 80 characters.
    let probe: String = near.chars().take(20).collect();
    let offset = if probe.is_empty() {
        rest.trim_end().len()
    } else {
        rest.find(&probe)?
    };
    let before = &statement[..line_start + offset];
    u32::try_from(before.chars().count() + 1).ok()
}

/// Starts the connection task. It runs the jobs in sequence until the session drops
/// its sender, and then closes the connection.
pub fn spawn(mut conn: Conn) -> mpsc::UnboundedSender<Job> {
    let (sender, mut receiver) = mpsc::unbounded_channel::<Job>();
    tokio::spawn(async move {
        while let Some(job) = receiver.recv().await {
            job(&mut conn).await;
        }
        let _ = conn.disconnect().await;
    });
    sender
}

/// Sends a job and returns the receiver of its answer.
///
/// # Errors
///
/// Returns a lost connection if the connection task is gone.
pub fn send<T, F>(
    jobs: &mpsc::UnboundedSender<Job>,
    job: F,
) -> Result<oneshot::Receiver<T>, QueryError>
where
    T: Send + 'static,
    F: for<'c> FnOnce(&'c mut Conn) -> BoxFuture<'c, T> + Send + 'static,
{
    let (sender, receiver) = oneshot::channel();
    let job: Job = Box::new(move |conn: &mut Conn| {
        Box::pin(async move {
            let answer = job(conn).await;
            let _ = sender.send(answer);
        })
    });
    jobs.send(job).map_err(|_| connection_lost(None))?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_position_of_a_syntax_error_is_the_text_near_it() {
        let message = "You have an error in your SQL syntax; check the manual that corresponds to \
                       your MySQL server version for the right syntax to use near 'FORM t' at line 2";
        let statement = "SELECT a\n  FORM t";

        assert_eq!(syntax_position(message, statement), Some(12));
        assert_eq!(syntax_position("... near '' at line 1", "SELECT"), Some(7));
        assert_eq!(syntax_position("Unknown column 'x'", "SELECT x"), None);
    }
}

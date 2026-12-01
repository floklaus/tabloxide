//! The task that owns the SQL Server connection. A result stream of the driver
//! borrows the connection while the user reads its pages. Thus one task keeps the
//! connection, and the session sends it jobs.
//!
//! A stop (a cancel or the end of the query timeout) is a signal to the active job.
//! The job drops the borrow of the connection and sends the TDS Attention signal,
//! which stops the request on the server.

use crate::connect::Conn;
use futures_util::future::BoxFuture;
use std::sync::{Arc, Mutex};
use tabloxide_core::{QueryError, QueryErrorKind};
use tokio::sync::{mpsc, oneshot, watch};

/// One job of the connection task. It has the connection until its future completes.
pub type Job = Box<dyn for<'c> FnOnce(&'c mut Conn) -> BoxFuture<'c, ()> + Send>;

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

/// The stop signal of a session. Each stop increments the counter.
pub struct Stopper {
    signal: watch::Sender<u64>,
    reason: Mutex<Option<StopReason>>,
}

impl Default for Stopper {
    fn default() -> Self {
        Self {
            signal: watch::channel(0).0,
            reason: Mutex::new(None),
        }
    }
}

impl Stopper {
    /// Stops the active job.
    pub fn stop(&self, reason: StopReason) {
        if let Ok(mut current) = self.reason.lock() {
            *current = Some(reason);
        }
        self.signal
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    /// The signal for a job that starts now. An earlier stop does not count.
    pub fn listen(self: &Arc<Self>) -> Signal {
        if let Ok(mut current) = self.reason.lock() {
            *current = None;
        }
        Signal {
            receiver: self.signal.subscribe(),
            stopper: Arc::clone(self),
        }
    }

    fn reason(&self) -> Option<StopReason> {
        self.reason.lock().ok().and_then(|reason| *reason)
    }
}

/// The stop signal of one job.
pub struct Signal {
    receiver: watch::Receiver<u64>,
    stopper: Arc<Stopper>,
}

/// A job stopped because of a cancel or the query timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped;

impl Signal {
    /// Runs `operation` until it completes or a stop comes.
    pub async fn guard<T>(&mut self, operation: impl Future<Output = T>) -> Result<T, Stopped> {
        tokio::pin!(operation);
        tokio::select! {
            biased;
            changed = self.receiver.changed() => match changed {
                Ok(()) => Err(Stopped),
                // The session is gone. The operation can complete.
                Err(_) => Ok(operation.await),
            },
            result = &mut operation => Ok(result),
        }
    }

    /// The error of a stopped job.
    pub fn error(&self) -> QueryError {
        match self.stopper.reason() {
            Some(StopReason::Timeout) => timed_out(),
            _ => cancelled(),
        }
    }
}

/// Sends the Attention signal after a stop. The caller dropped each borrow of the
/// connection before.
pub async fn attention(conn: &mut Conn) -> Result<(), QueryError> {
    conn.cancel_query().await.map_err(|error| {
        connection_lost(Some(format!("The stop of the statement failed: {error}")))
    })
}

/// Maps a failure of the driver to a query error.
pub fn query_error(error: &tiberius::error::Error, statement: &str) -> QueryError {
    use tiberius::error::Error;
    match error {
        Error::Server(token) => QueryError {
            code: Some(token.code().to_string()),
            position: position(token.message(), token.line(), statement),
            detail: Some(format!(
                "SQL Server error {}, severity {}, state {}",
                token.code(),
                token.class(),
                token.state()
            )),
            ..QueryError::new(QueryErrorKind::Database, token.message())
        },
        Error::Io { message, .. } => connection_lost(Some(message.clone())),
        Error::Protocol(message) => connection_lost(Some(message.to_string())),
        other => QueryError::new(QueryErrorKind::Other, other.to_string()),
    }
}

/// The position of an error in characters, from 1. SQL Server gives the line, and
/// for a syntax error the text near the error: `Incorrect syntax near 'x'.` Without
/// such a text, the position is the first character of the line.
pub fn position(message: &str, line: u32, statement: &str) -> Option<u32> {
    let line = usize::try_from(line).ok()?.checked_sub(1)?;
    let line_start: usize = statement
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum();
    let rest = statement.get(line_start..)?;
    let near = message
        .find("near '")
        .map(|start| &message[start + "near '".len()..])
        .and_then(|tail| tail.rfind('\'').map(|end| &tail[..end]))
        .filter(|near| !near.is_empty());
    let offset = match near {
        Some(near) => rest.split('\n').next().and_then(|text| text.find(near))?,
        None => rest.len() - rest.trim_start().len(),
    };
    u32::try_from(statement[..line_start + offset].chars().count() + 1).ok()
}

/// Starts the connection task. It runs the jobs in sequence until the session drops
/// its sender, and then closes the connection.
pub fn spawn(mut conn: Conn) -> mpsc::UnboundedSender<Job> {
    let (sender, mut receiver) = mpsc::unbounded_channel::<Job>();
    tokio::spawn(async move {
        while let Some(job) = receiver.recv().await {
            job(&mut conn).await;
        }
        let _ = conn.close().await;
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
    fn the_position_is_the_text_near_the_error_or_the_line() {
        let statement = "SELECT 1\n  FORM t";
        assert_eq!(
            position("Incorrect syntax near 't'.", 2, statement),
            Some(17)
        );
        assert_eq!(position("Invalid object name 'x'.", 2, statement), Some(12));
        assert_eq!(
            position("Incorrect syntax near 'FORM'.", 2, statement),
            Some(12)
        );
        assert_eq!(position("anything", 0, statement), None);
    }

    #[tokio::test]
    async fn a_stop_before_the_job_starts_does_not_count() {
        let stopper = Arc::new(Stopper::default());
        stopper.stop(StopReason::Cancel);
        let mut signal = stopper.listen();

        assert_eq!(signal.guard(async { 1 }).await, Ok(1));
        stopper.stop(StopReason::Timeout);
        assert_eq!(
            signal.guard(std::future::pending::<i32>()).await,
            Err(Stopped)
        );
        assert_eq!(signal.error().kind, QueryErrorKind::Timeout);
    }
}

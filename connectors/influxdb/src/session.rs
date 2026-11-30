//! One InfluxDB 3 session: it runs SQL statements and reads the catalog.

use crate::client::{Client, WriteError, status_of};
use crate::{catalog, edit, explain, value};
use arrow_array::RecordBatch;
use arrow_flight::decode::FlightRecordBatchStream;
use async_trait::async_trait;
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::sql::first_keyword;
use tabloxide_core::{
    CancelHandle, Column, Completion, EditCheck, EditOutcome, EditTarget, Page, PlanText,
    QueryError, QueryErrorKind, RelationDetail, RelationInfo, ResultStream, Row, RowChange,
    SchemaInfo, ServerInfo, Session,
};
use tokio::sync::watch;
use tokio::time::Instant;

/// The first words of the statements that only read. A read-only connection runs
/// only these statements.
const READ_WORDS: [&str; 8] = [
    "select", "with", "show", "explain", "describe", "desc", "values", "table",
];

fn cancelled() -> QueryError {
    QueryError::new(QueryErrorKind::Cancelled, "The statement was cancelled.")
}

fn timed_out() -> QueryError {
    QueryError::new(
        QueryErrorKind::Timeout,
        "The statement did not end in the query timeout of the connection.",
    )
}

fn other(message: impl Into<String>) -> QueryError {
    QueryError::new(QueryErrorKind::Other, message)
}

/// Reads the position of an error in the statement, in characters. The parser of the
/// server gives it as `Line: 2, Column: 8`.
fn position(message: &str, statement: &str) -> Option<u32> {
    let number_after = |label: &str| -> Option<usize> {
        let rest = &message[message.rfind(label)? + label.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let line = number_after("Line: ")?;
    let column = number_after("Column: ")?;
    if line == 0 || column == 0 {
        return None;
    }
    let before: usize = statement
        .split('\n')
        .take(line - 1)
        .map(|text| text.chars().count() + 1)
        .sum();
    u32::try_from(before + column).ok()
}

/// Maps a gRPC status of a statement to a query error.
fn query_error(status: &tonic::Status, statement: &str) -> QueryError {
    use tonic::Code;
    let message = if status.message().is_empty() {
        format!("The server refused the statement ({:?}).", status.code())
    } else {
        status.message().to_owned()
    };
    let (kind, hint) = match status.code() {
        // A status with a cause comes from the connection, not from the server. For
        // example, the server stopped while it sent a result.
        _ if std::error::Error::source(status).is_some() => (QueryErrorKind::ConnectionLost, None),
        Code::DeadlineExceeded => (QueryErrorKind::Timeout, None),
        Code::Unavailable => (QueryErrorKind::ConnectionLost, None),
        Code::Unauthenticated | Code::PermissionDenied => (
            QueryErrorKind::Database,
            Some("Check that the token can read the database."),
        ),
        Code::ResourceExhausted => (
            QueryErrorKind::Database,
            Some("Use a smaller time range, or select fewer columns."),
        ),
        _ => (QueryErrorKind::Database, None),
    };
    QueryError {
        kind,
        position: position(&message, statement),
        hint: hint.map(str::to_owned),
        ..QueryError::new(kind, message)
    }
}

/// `true` if the statement only reads.
fn is_read(statement: &str) -> bool {
    first_keyword(statement).is_some_and(|word| READ_WORDS.contains(&word.as_str()))
}

/// Removes the semicolon at the end of a statement.
fn without_semicolon(statement: &str) -> &str {
    statement.trim().trim_end_matches(';').trim_end()
}

/// The stop conditions of one statement: a cancel, and the end of the query timeout.
struct Limits {
    signal: watch::Receiver<u64>,
    deadline: Option<Instant>,
}

impl Limits {
    /// Runs `operation` until it completes, a cancel comes, or the timeout ends.
    async fn guard<T>(&mut self, operation: impl Future<Output = T>) -> Result<T, QueryError> {
        let deadline = self.deadline;
        let limit = async {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        // The sequence is fixed. A cancel has the first turn. An answer that is there
        // has its turn before the timeout.
        tokio::select! {
            biased;
            // An error tells that the session is gone. Then the statement stops too.
            _ = self.signal.changed() => Err(cancelled()),
            result = operation => Ok(result),
            () = limit => Err(timed_out()),
        }
    }
}

/// The time now in nanoseconds since 1970.
fn now_nanos() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
        })
}

/// Cancels the active statement of a session.
struct InfluxCancel(Arc<watch::Sender<u64>>);

#[async_trait]
impl CancelHandle for InfluxCancel {
    async fn cancel(&self) -> Result<(), QueryError> {
        self.0
            .send_modify(|generation| *generation = generation.wrapping_add(1));
        Ok(())
    }
}

pub struct InfluxSession {
    client: Client,
    info: ServerInfo,
    read_only: bool,
    query_timeout: Option<Duration>,
    cancel: Arc<watch::Sender<u64>>,
}

impl InfluxSession {
    pub fn new(
        client: Client,
        info: ServerInfo,
        read_only: bool,
        query_timeout_secs: Option<u32>,
    ) -> Self {
        Self {
            client,
            info,
            read_only,
            query_timeout: query_timeout_secs.map(|secs| Duration::from_secs(u64::from(secs))),
            cancel: Arc::new(watch::channel(0).0),
        }
    }

    /// The stop conditions of a statement that starts now.
    fn limits(&self) -> Limits {
        Limits {
            signal: self.cancel.subscribe(),
            deadline: self.query_timeout.map(|timeout| Instant::now() + timeout),
        }
    }

    /// Runs a statement of the connector and reads all its rows as text.
    async fn rows_of(&self, sql: &str) -> Result<Vec<Row>, QueryError> {
        let batches = self
            .limits()
            .guard(self.client.collect(sql))
            .await?
            .map_err(|error| query_error(&status_of(error), sql))?;
        value::all_rows(&batches).map_err(|error| other(error.to_string()))
    }

    /// Runs an `EXPLAIN` statement and reads its rows: the plan type and the plan.
    async fn explain_rows(&self, sql: &str) -> Result<Vec<explain::ExplainRow>, QueryError> {
        let rows = self.rows_of(sql).await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let mut cells = row.into_iter().map(Option::unwrap_or_default);
                (
                    cells.next().unwrap_or_default(),
                    cells.next().unwrap_or_default(),
                )
            })
            .collect())
    }
}

#[async_trait]
impl Session for InfluxSession {
    fn server_info(&self) -> &ServerInfo {
        &self.info
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::new(InfluxCancel(Arc::clone(&self.cancel)))
    }

    async fn execute(&mut self, statement: &str) -> Result<Box<dyn ResultStream>, QueryError> {
        if self.read_only && !is_read(statement) {
            return Err(QueryError::new(
                QueryErrorKind::Database,
                "The connection is read-only. It runs only statements that read data.",
            ));
        }
        let mut limits = self.limits();
        let stream = limits
            .guard(self.client.query(statement))
            .await?
            .map_err(|status| query_error(&status, statement))?;
        Ok(Box::new(
            BatchStream::start(stream, limits, statement).await?,
        ))
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        let rows = self.rows_of(catalog::SCHEMAS_QUERY).await?;
        Ok(catalog::schemas(&rows))
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        let rows = self.rows_of(&catalog::relations_query(schema)).await?;
        Ok(catalog::relations(&rows))
    }

    async fn relation_detail(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<RelationDetail, QueryError> {
        let columns = self
            .rows_of(&catalog::columns_query(schema, relation))
            .await?;
        if columns.is_empty() {
            return Err(QueryError::new(
                QueryErrorKind::Database,
                format!("The table `{schema}.{relation}` does not exist."),
            ));
        }
        // Not each InfluxDB 3 product has the table of the roles. Without it, the
        // columns have only the types of the engine.
        let roles = if schema == catalog::USER_SCHEMA {
            match self.rows_of(&catalog::roles_query(relation)).await {
                Ok(roles) => roles,
                Err(error) if error.kind == QueryErrorKind::Database => Vec::new(),
                // A cancel or a lost connection is not an answer about the roles.
                Err(error) => return Err(error),
            }
        } else {
            Vec::new()
        };
        Ok(catalog::detail(&columns, &roles))
    }

    async fn sample_statement(&self, schema: &str, relation: &str, limit: u32) -> String {
        catalog::sample_statement(schema, relation, limit)
    }

    async fn check_edit(&mut self, statement: &str, columns: &[String]) -> EditCheck {
        if self.read_only {
            return EditCheck::ReadOnly {
                reason: "The connection is read-only.".to_owned(),
            };
        }
        let table = match edit::measurement(statement) {
            Ok(table) => table,
            Err(reason) => return EditCheck::ReadOnly { reason },
        };
        match self
            .rows_of(&catalog::columns_query(catalog::USER_SCHEMA, &table))
            .await
        {
            Ok(rows) => {
                let table_columns: Vec<(String, String)> = rows
                    .iter()
                    .map(|row| {
                        let text =
                            |index: usize| row.get(index).cloned().flatten().unwrap_or_default();
                        (text(0), text(1))
                    })
                    .collect();
                edit::check(&table, columns, &table_columns)
            }
            Err(error) => EditCheck::ReadOnly {
                reason: format!(
                    "The columns of the measurement are not known: {}",
                    error.message
                ),
            },
        }
    }

    async fn edit_statements(
        &mut self,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> Result<Vec<String>, QueryError> {
        let lines = edit::new_lines(target, changes).map_err(|(_, error)| error)?;
        // A line without a time gets the time of the commit.
        Ok(lines
            .iter()
            .map(|line| match line.time {
                Some(time) => format!("{} {time}", line.text),
                None => line.text.clone(),
            })
            .collect())
    }

    async fn apply_edits(&mut self, target: &EditTarget, changes: &[RowChange]) -> EditOutcome {
        let fail = |change: Option<usize>, error: QueryError| EditOutcome::Failed {
            change: change.and_then(|index| u32::try_from(index).ok()),
            error,
            committed: Vec::new(),
        };
        if self.read_only {
            return fail(None, edit::change_error("The connection is read-only."));
        }
        let lines = match edit::new_lines(target, changes) {
            Ok(lines) => lines,
            Err((index, error)) => return fail(Some(index), error),
        };
        // Each row without a time gets a different time. Else two rows of the same
        // series would be one point.
        let now = now_nanos();
        let times: Vec<i64> = lines
            .iter()
            .zip(0_i64..)
            .map(|(line, offset)| line.time.unwrap_or(now + offset))
            .collect();
        let body: Vec<String> = lines
            .iter()
            .zip(&times)
            .map(|(line, time)| line.with_time(*time))
            .collect();
        match self
            .limits()
            .guard(self.client.write_lines(body.join("\n")))
            .await
        {
            Err(error) => return fail(None, error),
            Ok(Err(WriteError::Connection(detail))) => {
                return fail(
                    None,
                    QueryError {
                        detail: Some(detail),
                        ..QueryError::new(
                            QueryErrorKind::ConnectionLost,
                            "The write did not reach the server. No row is added.",
                        )
                    },
                );
            }
            Ok(Err(WriteError::Refused { status, body })) => {
                return fail(
                    edit::refused_line(&body),
                    QueryError {
                        detail: Some(format!("HTTP status {status}")),
                        ..edit::change_error(format!(
                            "The server refused the new rows. No row is added. {}",
                            edit::refusal_message(&body)
                        ))
                    },
                );
            }
            Ok(Ok(())) => {}
        }
        let mut rows = Vec::with_capacity(lines.len());
        for ((line, time), change) in lines.iter().zip(&times).zip(changes) {
            let stored = self
                .rows_of(&edit::read_back_query(target, line, *time))
                .await
                .ok()
                .and_then(|found| {
                    (found.len() == 1)
                        .then(|| found.into_iter().next())
                        .flatten()
                });
            let row = stored.unwrap_or_else(|| match change {
                RowChange::Insert { cells } => edit::row_of_cells(target, cells),
                _ => Row::new(),
            });
            rows.push(Some(row));
        }
        EditOutcome::Committed { rows }
    }

    async fn read_plan(&mut self, statement: &str, run: bool) -> Result<PlanText, QueryError> {
        let statement = without_semicolon(statement);
        let estimate = format!("EXPLAIN {statement}");
        let mut rows = self.explain_rows(&estimate).await?;
        let shown = if run {
            let measure = format!("EXPLAIN ANALYZE {statement}");
            rows.extend(self.explain_rows(&measure).await?);
            measure
        } else {
            estimate
        };
        Ok(PlanText {
            text: explain::original(&rows),
            statement: shown,
            plan: explain::plan(&rows),
        })
    }
}

/// The result of one statement. It reads a batch of rows from the server only when
/// a page needs it.
struct BatchStream {
    /// `None` after the last batch, after a failure, and after a cancel.
    stream: Option<FlightRecordBatchStream>,
    columns: Option<Vec<Column>>,
    /// The batch that is not completely read, and the index of its next row.
    current: Option<(RecordBatch, usize)>,
    total_rows: u64,
    limits: Limits,
    statement: String,
}

impl BatchStream {
    /// Waits for the start of a result: the columns, and the first rows if the
    /// result has rows.
    ///
    /// The query timeout is the limit for this wait only. After it, the user decides
    /// when the next page comes, and a slow reader is not a slow statement.
    async fn start(
        mut stream: FlightRecordBatchStream,
        mut limits: Limits,
        statement: &str,
    ) -> Result<Self, QueryError> {
        // The server sends the columns before the first rows.
        let first = match limits.guard(stream.next()).await? {
            Some(Ok(batch)) => Some(batch),
            Some(Err(error)) => return Err(query_error(&status_of(error), statement)),
            None => None,
        };
        limits.deadline = None;
        let columns = stream
            .schema()
            .map(|schema| value::columns(schema))
            .or_else(|| first.as_ref().map(|batch| value::columns(&batch.schema())));
        Ok(Self {
            stream: first.is_some().then_some(stream),
            columns,
            current: first.map(|batch| (batch, 0)),
            total_rows: 0,
            limits,
            statement: statement.to_owned(),
        })
    }

    /// Reads the next batch. `None` is the end of the result.
    async fn next_batch(&mut self) -> Result<Option<RecordBatch>, QueryError> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(None);
        };
        let next = match self.limits.guard(stream.next()).await {
            Ok(next) => next,
            Err(error) => {
                // The drop of the stream stops the statement on the server.
                self.stream = None;
                return Err(error);
            }
        };
        match next {
            Some(Ok(batch)) => Ok(Some(batch)),
            Some(Err(error)) => {
                self.stream = None;
                Err(query_error(&status_of(error), &self.statement))
            }
            None => {
                self.stream = None;
                Ok(None)
            }
        }
    }
}

#[async_trait]
impl ResultStream for BatchStream {
    fn columns(&self) -> Option<&[Column]> {
        self.columns.as_deref()
    }

    async fn next_page(&mut self, max_rows: usize) -> Result<Page, QueryError> {
        let max_rows = max_rows.max(1);
        let mut rows = Vec::new();
        loop {
            if let Some((batch, offset)) = self.current.as_mut() {
                let count = (batch.num_rows() - *offset).min(max_rows - rows.len());
                rows.extend(
                    value::rows(batch, *offset, count).map_err(|error| other(error.to_string()))?,
                );
                *offset += count;
                if *offset >= batch.num_rows() {
                    self.current = None;
                }
            }
            if rows.len() >= max_rows {
                self.total_rows += rows.len() as u64;
                return Ok(Page { rows, end: None });
            }
            match self.next_batch().await? {
                Some(batch) => self.current = Some((batch, 0)),
                None => {
                    self.total_rows += rows.len() as u64;
                    return Ok(Page {
                        rows,
                        end: Some(Completion::new(self.total_rows)),
                    });
                }
            }
        }
    }

    async fn close(self: Box<Self>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_position_comes_from_the_line_and_the_column() {
        let message = "SQL error: ParserError(\"Expected: an expression, found: FROM at Line: 2, Column: 3\")";
        let statement = "SELECT\n  FROM home";

        assert_eq!(position(message, statement), Some(10));
        assert_eq!(position("at Line: 1, Column: 1", "SELEC 1"), Some(1));
        assert_eq!(position("table 'public.iox.nope' not found", "x"), None);
        assert_eq!(position("at Line: 0, Column: 0", "x"), None);
    }

    #[test]
    fn a_status_becomes_a_query_error() {
        let parse = query_error(
            &tonic::Status::invalid_argument(
                "SQL error: ParserError(\"found: SELEC at Line: 1, Column: 1\")",
            ),
            "SELEC 1",
        );
        let lost = query_error(&tonic::Status::unavailable("connection closed"), "SELECT 1");
        let token = query_error(&tonic::Status::permission_denied(""), "SELECT 1");

        assert_eq!(parse.kind, QueryErrorKind::Database);
        assert_eq!(parse.position, Some(1));
        assert!(parse.message.contains("ParserError"));
        assert_eq!(lost.kind, QueryErrorKind::ConnectionLost);
        assert!(token.hint.unwrap().contains("token"));
        assert!(token.message.contains("PermissionDenied"));
    }

    use arrow_array::{ArrayRef, Int64Array};
    use arrow_flight::encode::FlightDataEncoderBuilder;
    use arrow_flight::error::FlightError;
    use arrow_schema::{DataType, Field, Schema, SchemaRef};
    use futures_util::stream::{self, Stream};

    fn schema() -> SchemaRef {
        Arc::new(Schema::new(vec![Field::new("n", DataType::Int64, true)]))
    }

    fn batch(values: std::ops::Range<i64>) -> RecordBatch {
        let column: ArrayRef = Arc::new(Int64Array::from_iter_values(values));
        RecordBatch::try_new(schema(), vec![column]).unwrap()
    }

    /// The data of a result as the server sends it: the columns, then the batches.
    fn flight(
        batches: impl Stream<Item = Result<RecordBatch, FlightError>> + Send + 'static,
    ) -> FlightRecordBatchStream {
        let data = FlightDataEncoderBuilder::new()
            .with_schema(schema())
            .build(batches);
        FlightRecordBatchStream::new_from_flight_data(data)
    }

    fn limits(deadline: Option<Instant>) -> (watch::Sender<u64>, Limits) {
        let (sender, signal) = watch::channel(0_u64);
        (sender, Limits { signal, deadline })
    }

    /// A result with these batches, and its session. The session must stay: a
    /// result of a session that is gone stops as with a cancel.
    async fn started(batches: Vec<RecordBatch>) -> (watch::Sender<u64>, BatchStream) {
        let (session, limits) = limits(None);
        let data = flight(stream::iter(batches.into_iter().map(Ok)));
        let result = BatchStream::start(data, limits, "").await.unwrap();
        (session, result)
    }

    #[tokio::test]
    async fn a_result_of_a_session_that_is_gone_stops() {
        let (session, mut result) = started(vec![batch(0..2), batch(2..4)]).await;
        drop(session);

        let error = result.next_page(10).await.unwrap_err();

        assert_eq!(error.kind, QueryErrorKind::Cancelled);
    }

    fn numbers(page: &Page) -> Vec<i64> {
        page.rows
            .iter()
            .map(|row| row[0].as_deref().unwrap().parse().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn the_pages_have_each_row_one_time_across_the_batches() {
        let (_session, mut result) = started(vec![batch(0..3), batch(3..7), batch(7..8)]).await;

        let first = result.next_page(2).await.unwrap();
        let second = result.next_page(4).await.unwrap();
        let third = result.next_page(100).await.unwrap();

        assert_eq!(numbers(&first), [0, 1]);
        assert!(first.end.is_none());
        assert_eq!(numbers(&second), [2, 3, 4, 5], "a page can end in a batch");
        assert!(second.end.is_none());
        assert_eq!(numbers(&third), [6, 7]);
        assert_eq!(third.end.unwrap().affected_rows, 8);
    }

    #[tokio::test]
    async fn a_page_that_ends_with_the_last_batch_has_an_empty_page_after_it() {
        let (_session, mut result) = started(vec![batch(0..2), batch(2..4)]).await;

        let full = result.next_page(4).await.unwrap();
        let end = result.next_page(4).await.unwrap();
        let after_end = result.next_page(4).await.unwrap();

        assert_eq!(numbers(&full), [0, 1, 2, 3]);
        assert!(full.end.is_none(), "the server did not send the end yet");
        assert!(end.rows.is_empty());
        assert_eq!(end.end.unwrap().affected_rows, 4);
        assert!(after_end.rows.is_empty());
        assert_eq!(after_end.end.unwrap().affected_rows, 4);
    }

    #[tokio::test]
    async fn a_result_without_rows_has_its_columns() {
        let (_session, mut result) = started(Vec::new()).await;

        let names: Vec<String> = result
            .columns()
            .unwrap()
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let page = result.next_page(10).await.unwrap();

        assert_eq!(names, ["n"]);
        assert!(page.rows.is_empty());
        assert_eq!(page.end.unwrap().affected_rows, 0);
    }

    #[tokio::test]
    async fn a_batch_without_rows_does_not_end_the_result() {
        let (_session, mut result) = started(vec![batch(0..2), batch(0..0), batch(2..3)]).await;

        let page = result.next_page(10).await.unwrap();

        assert_eq!(numbers(&page), [0, 1, 2]);
        assert_eq!(page.end.unwrap().affected_rows, 3);
    }

    #[tokio::test]
    async fn a_cancel_between_two_pages_stops_the_result() {
        let (sender, limits) = limits(None);
        // The server sends one batch and then waits.
        let batches = stream::iter(vec![Ok(batch(0..2))]).chain(stream::pending());
        let mut result = BatchStream::start(flight(batches), limits, "")
            .await
            .unwrap();
        let first = result.next_page(2).await.unwrap();
        sender.send_modify(|generation| *generation += 1);

        let error = result.next_page(2).await.unwrap_err();
        let after = result.next_page(2).await.unwrap();

        assert_eq!(numbers(&first), [0, 1]);
        assert_eq!(error.kind, QueryErrorKind::Cancelled);
        assert!(after.end.is_some(), "the result is closed after the cancel");
    }

    #[tokio::test]
    async fn the_query_timeout_is_for_the_start_of_a_result_only() {
        let deadline = Instant::now() + Duration::from_millis(40);
        let (_sender, limits) = limits(Some(deadline));
        let batches = stream::iter(vec![Ok(batch(0..2)), Ok(batch(2..4))]);
        let mut result = BatchStream::start(flight(batches), limits, "")
            .await
            .unwrap();

        // The user reads the next page after the query timeout.
        tokio::time::sleep(Duration::from_millis(80)).await;
        let first = result.next_page(2).await.unwrap();
        let second = result.next_page(10).await.unwrap();

        assert_eq!(numbers(&first), [0, 1]);
        assert_eq!(numbers(&second), [2, 3]);
        assert!(second.end.is_some());
    }

    #[tokio::test]
    async fn a_statement_that_does_not_start_in_the_query_timeout_fails() {
        let (_sender, limits) = limits(Some(Instant::now() + Duration::from_millis(20)));

        let result = BatchStream::start(flight(stream::pending()), limits, "").await;

        assert_eq!(result.err().unwrap().kind, QueryErrorKind::Timeout);
    }

    #[tokio::test]
    async fn a_failure_of_the_server_in_a_result_is_an_error_of_the_page() {
        let failure = FlightError::Tonic(Box::new(tonic::Status::resource_exhausted(
            "the query used too much memory",
        )));
        let batches = stream::iter(vec![Ok(batch(0..2)), Err(failure)]);
        let (_sender, limits) = limits(None);
        let mut result = BatchStream::start(flight(batches), limits, "")
            .await
            .unwrap();

        let error = result.next_page(10).await.unwrap_err();

        assert_eq!(error.kind, QueryErrorKind::Database);
        assert!(error.message.contains("too much memory"));
        assert!(error.hint.unwrap().contains("smaller time range"));
    }

    #[test]
    fn a_status_from_the_connection_is_a_lost_connection() {
        let cause = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "broken pipe");
        let from_connection = tonic::Status::from_error(Box::new(cause));
        let from_server = tonic::Status::cancelled("the server stopped the statement");

        assert_eq!(
            query_error(&from_connection, "SELECT 1").kind,
            QueryErrorKind::ConnectionLost
        );
        assert_eq!(
            query_error(&from_server, "SELECT 1").kind,
            QueryErrorKind::Database,
            "only the cancel of the user gives the kind `cancelled`"
        );
    }

    #[test]
    fn a_read_only_connection_knows_the_statements_that_read() {
        for statement in [
            "SELECT 1",
            "  -- newest rows\n select * from home",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "SHOW TABLES",
            "EXPLAIN SELECT 1",
            "DESCRIBE home",
        ] {
            assert!(is_read(statement), "{statement}");
        }
        for statement in [
            "DELETE FROM home",
            "CREATE TABLE a (b int)",
            "(SELECT 1)",
            "",
        ] {
            assert!(!is_read(statement), "{statement}");
        }
    }

    #[test]
    fn the_plan_statement_has_no_semicolon() {
        assert_eq!(without_semicolon(" SELECT 1 ;\n"), "SELECT 1");
        assert_eq!(without_semicolon("SELECT ';'"), "SELECT ';'");
    }

    #[tokio::test]
    async fn a_cancel_stops_a_statement_that_waits() {
        let (sender, signal) = watch::channel(0_u64);
        let mut limits = Limits {
            signal,
            deadline: None,
        };
        sender.send_modify(|generation| *generation += 1);

        let result = limits.guard(std::future::pending::<()>()).await;

        assert_eq!(result.unwrap_err().kind, QueryErrorKind::Cancelled);
    }

    #[tokio::test]
    async fn the_query_timeout_stops_a_statement_that_waits() {
        let (_sender, signal) = watch::channel(0_u64);
        let mut limits = Limits {
            signal,
            deadline: Some(Instant::now() + Duration::from_millis(20)),
        };

        let result = limits.guard(std::future::pending::<()>()).await;

        assert_eq!(result.unwrap_err().kind, QueryErrorKind::Timeout);
    }
}

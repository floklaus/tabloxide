//! One SQL Server session: it runs statements, reads the catalog, reads plans, and
//! commits the changes of the grid.

use crate::connect::Conn;
use crate::worker::{self, Job, Signal, StopReason, Stopped, Stopper, connection_lost};
use crate::{catalog, edit, explain, value};
use async_trait::async_trait;
use futures_util::TryStreamExt;
use futures_util::future::BoxFuture;
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::sql::{Dialect, first_keyword_in, has_word_in};
use tabloxide_core::{
    CancelHandle, Column, Completion, EditCheck, EditOutcome, EditTarget, Page, PlanText,
    QueryError, QueryErrorKind, RelationDetail, RelationInfo, ResultStream, Row, RowChange,
    SchemaInfo, ServerInfo, Session,
};
use tiberius::{QueryItem, ToSql};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

/// The message of a batch with more than one result set.
const MORE_RESULTS: &str =
    "The statement returned more than one result. The grid shows the first one.";

/// The words that make a statement change data, also after `WITH` or in `SELECT INTO`.
const WRITE_WORDS: [&str; 7] = [
    "into", "insert", "update", "delete", "merge", "exec", "execute",
];

/// `true` if the statement only reads. A read-only connection runs only such
/// statements: SQL Server has no read-only session.
fn is_read(statement: &str) -> bool {
    let dialect = Dialect::SqlServer;
    first_keyword_in(statement, dialect).is_some_and(|word| word == "select" || word == "with")
        && !WRITE_WORDS
            .iter()
            .any(|word| has_word_in(statement, word, dialect))
}

/// The start of a result.
enum Start {
    Rows(Vec<Column>),
    Done(Completion),
}

struct PageRequest {
    max_rows: usize,
    reply: oneshot::Sender<Result<Page, QueryError>>,
}

/// The number of rows of the last statement. `@@ROWCOUNT` keeps its value into the
/// next batch.
async fn row_count(conn: &mut Conn) -> Result<u64, tiberius::error::Error> {
    let row = conn
        .simple_query("SELECT CAST(@@ROWCOUNT AS bigint)")
        .await?
        .into_row()
        .await?;
    Ok(row
        .and_then(|row| row.get::<i64, _>(0))
        .and_then(|count| u64::try_from(count).ok())
        .unwrap_or(0))
}

/// Stops the active request and answers with the error of the stop.
async fn stop_request(conn: &mut Conn, signal: &Signal) -> QueryError {
    match worker::attention(conn).await {
        Ok(()) => signal.error(),
        Err(error) => error,
    }
}

/// Who waits for the answer after the job stopped the request.
enum Waiter {
    Start(oneshot::Sender<Result<Start, QueryError>>),
    Page(oneshot::Sender<Result<Page, QueryError>>),
    /// The next page request, which can still come.
    Next(mpsc::Receiver<PageRequest>),
}

/// What the job must do with the connection after the result stream is dropped.
enum After {
    Nothing,
    /// The statement has no result set: read its row count.
    RowCount(oneshot::Sender<Result<Start, QueryError>>),
    /// Send the Attention signal, and give its error to the waiter.
    Stop(Waiter),
    /// Send the Attention signal. Nobody waits for an answer.
    Close,
}

/// Reads the result of a statement through its stream. The stream borrows the
/// connection. Thus the work with the connection after the stream comes back as
/// [`After`], and the caller does it.
async fn read_result(
    conn: &mut Conn,
    sql: &str,
    signal: &mut Signal,
    start: oneshot::Sender<Result<Start, QueryError>>,
    mut pages: mpsc::Receiver<PageRequest>,
) -> After {
    let opened = signal
        .guard(async {
            let mut stream = conn.simple_query(sql).await?;
            let columns = stream.columns().await?.map(<[tiberius::Column]>::to_vec);
            Ok::<_, tiberius::error::Error>((stream, columns))
        })
        .await;
    let (mut stream, columns) = match opened {
        Err(Stopped) => return After::Stop(Waiter::Start(start)),
        Ok(Err(error)) => {
            let _ = start.send(Err(worker::query_error(&error, sql)));
            return After::Nothing;
        }
        Ok(Ok((_, None))) => return After::RowCount(start),
        Ok(Ok((stream, Some(columns)))) => (stream, columns),
    };
    if start
        .send(Ok(Start::Rows(columns.iter().map(value::column).collect())))
        .is_err()
    {
        return After::Close;
    }
    let mut total_rows = 0_u64;
    // The first item is the metadata of the first result set.
    let mut seen_metadata = false;
    loop {
        let request = match signal.guard(pages.recv()).await {
            Ok(Some(request)) => request,
            // The stream closed before the end.
            Ok(None) => return After::Close,
            Err(Stopped) => return After::Stop(Waiter::Next(pages)),
        };
        let mut rows = Vec::new();
        let mut has_more = false;
        let mut is_end = false;
        while rows.len() < request.max_rows.max(1) {
            match signal.guard(stream.try_next()).await {
                Ok(Ok(Some(QueryItem::Row(row)))) => rows.push(value::row_text(row)),
                Ok(Ok(Some(QueryItem::Metadata(_)))) if !seen_metadata => seen_metadata = true,
                Ok(Ok(Some(QueryItem::Metadata(_)))) => {
                    // A second result set. The rest of the batch runs, without its rows.
                    has_more = true;
                    is_end = true;
                    loop {
                        match signal.guard(stream.try_next()).await {
                            Ok(Ok(Some(_))) => {}
                            Ok(Ok(None)) => break,
                            Ok(Err(error)) => {
                                let _ = request.reply.send(Err(worker::query_error(&error, sql)));
                                return After::Nothing;
                            }
                            Err(Stopped) => return After::Stop(Waiter::Page(request.reply)),
                        }
                    }
                    break;
                }
                Ok(Ok(None)) => {
                    is_end = true;
                    break;
                }
                Ok(Err(error)) => {
                    let _ = request.reply.send(Err(worker::query_error(&error, sql)));
                    return After::Nothing;
                }
                Err(Stopped) => return After::Stop(Waiter::Page(request.reply)),
            }
        }
        total_rows += rows.len() as u64;
        if is_end {
            let messages = if has_more {
                vec![MORE_RESULTS.to_owned()]
            } else {
                Vec::new()
            };
            let _ = request.reply.send(Ok(Page {
                rows,
                end: Some(Completion {
                    affected_rows: total_rows,
                    messages,
                }),
            }));
            return After::Nothing;
        }
        if request.reply.send(Ok(Page { rows, end: None })).is_err() {
            return After::Close;
        }
    }
}

/// The job of one statement. It sends the start of the result, and then reads one
/// page for each request, until the result ends or the stream closes.
async fn run_statement(
    conn: &mut Conn,
    sql: String,
    mut signal: Signal,
    start: oneshot::Sender<Result<Start, QueryError>>,
    pages: mpsc::Receiver<PageRequest>,
) {
    match read_result(conn, &sql, &mut signal, start, pages).await {
        After::Nothing => {}
        After::Close => {
            let _ = worker::attention(conn).await;
        }
        After::RowCount(start) => {
            let answer = match signal.guard(row_count(conn)).await {
                Ok(Ok(affected_rows)) => Ok(Start::Done(Completion::new(affected_rows))),
                Ok(Err(error)) => Err(worker::query_error(&error, &sql)),
                Err(Stopped) => Err(stop_request(conn, &signal).await),
            };
            let _ = start.send(answer);
        }
        After::Stop(waiter) => {
            let error = stop_request(conn, &signal).await;
            match waiter {
                Waiter::Start(start) => {
                    let _ = start.send(Err(error));
                }
                Waiter::Page(reply) => {
                    let _ = reply.send(Err(error));
                }
                Waiter::Next(mut pages) => {
                    if let Some(request) = pages.recv().await {
                        let _ = request.reply.send(Err(error));
                    }
                }
            }
        }
    }
}

/// Reads all rows of the first result set of a query with parameters.
pub(crate) async fn query_rows(
    conn: &mut Conn,
    signal: &mut Signal,
    sql: &str,
    params: &[String],
) -> Result<Vec<Row>, QueryError> {
    let refs: Vec<&dyn ToSql> = params.iter().map(|param| param as &dyn ToSql).collect();
    let answer = signal
        .guard(async { conn.query(sql, &refs).await?.into_first_result().await })
        .await;
    match answer {
        Ok(Ok(rows)) => Ok(rows.into_iter().map(value::row_text).collect()),
        Ok(Err(error)) => Err(worker::query_error(&error, sql)),
        Err(Stopped) => Err(stop_request(conn, signal).await),
    }
}

/// Cancels the active statement of a session.
struct SqlServerCancel(Arc<Stopper>);

#[async_trait]
impl CancelHandle for SqlServerCancel {
    async fn cancel(&self) -> Result<(), QueryError> {
        self.0.stop(StopReason::Cancel);
        Ok(())
    }
}

pub struct SqlServerSession {
    jobs: mpsc::UnboundedSender<Job>,
    info: ServerInfo,
    read_only: bool,
    query_timeout: Option<Duration>,
    stopper: Arc<Stopper>,
}

impl SqlServerSession {
    pub fn new(
        jobs: mpsc::UnboundedSender<Job>,
        info: ServerInfo,
        read_only: bool,
        query_timeout_secs: Option<u32>,
    ) -> Self {
        Self {
            jobs,
            info,
            read_only,
            query_timeout: query_timeout_secs.map(|secs| Duration::from_secs(u64::from(secs))),
            stopper: Arc::new(Stopper::default()),
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.query_timeout.map(|timeout| Instant::now() + timeout)
    }

    /// Waits for the answer of a job. At the end of the query timeout, the session
    /// stops the job and waits for its answer.
    async fn wait<T>(
        &self,
        receiver: oneshot::Receiver<T>,
        deadline: Option<Instant>,
    ) -> Result<T, QueryError> {
        let mut receiver = receiver;
        if let Some(deadline) = deadline {
            tokio::select! {
                answer = &mut receiver => return answer.map_err(|_| connection_lost(None)),
                () = tokio::time::sleep_until(deadline) => self.stopper.stop(StopReason::Timeout),
            }
        }
        receiver.await.map_err(|_| connection_lost(None))
    }

    /// Runs a job with the connection and a stop signal, in the query timeout.
    pub(crate) async fn with_conn<T, F>(&self, job: F) -> Result<T, QueryError>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(&'c mut Conn, Signal) -> BoxFuture<'c, Result<T, QueryError>>
            + Send
            + 'static,
    {
        let signal = self.stopper.listen();
        let receiver = worker::send(&self.jobs, move |conn: &mut Conn| job(conn, signal))?;
        self.wait(receiver, self.deadline()).await?
    }

    /// Runs a query of the connector with parameters and reads all its rows.
    pub(crate) async fn rows(
        &self,
        sql: &str,
        params: Vec<String>,
    ) -> Result<Vec<Row>, QueryError> {
        let sql = sql.to_owned();
        self.with_conn(move |conn, mut signal| {
            Box::pin(async move { query_rows(conn, &mut signal, &sql, &params).await })
        })
        .await
    }
}

/// The result of one statement. It reads a page from the connection task only when
/// the core needs it.
struct SqlServerStream {
    columns: Option<Vec<Column>>,
    pages: Option<mpsc::Sender<PageRequest>>,
    done: Option<Completion>,
}

#[async_trait]
impl ResultStream for SqlServerStream {
    fn columns(&self) -> Option<&[Column]> {
        self.columns.as_deref()
    }

    async fn next_page(&mut self, max_rows: usize) -> Result<Page, QueryError> {
        let Some(pages) = self.pages.as_ref() else {
            return Ok(Page {
                rows: Vec::new(),
                end: Some(self.done.take().unwrap_or_else(|| Completion::new(0))),
            });
        };
        let (reply, answer) = oneshot::channel();
        if pages.send(PageRequest { max_rows, reply }).await.is_err() {
            self.pages = None;
            return Err(connection_lost(None));
        }
        let page = answer.await.unwrap_or_else(|_| Err(connection_lost(None)));
        if !matches!(&page, Ok(Page { end: None, .. })) {
            self.pages = None;
        }
        page
    }

    async fn close(self: Box<Self>) {
        // The drop of the sender tells the job to stop the request.
    }
}

#[async_trait]
impl Session for SqlServerSession {
    fn server_info(&self) -> &ServerInfo {
        &self.info
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::new(SqlServerCancel(Arc::clone(&self.stopper)))
    }

    async fn execute(&mut self, statement: &str) -> Result<Box<dyn ResultStream>, QueryError> {
        if self.read_only && !is_read(statement) {
            return Err(QueryError::new(
                QueryErrorKind::Database,
                "The connection is read-only. It runs only statements that read data.",
            ));
        }
        let signal = self.stopper.listen();
        let (start_sender, start) = oneshot::channel();
        let (page_sender, pages) = mpsc::channel(1);
        let sql = statement.to_owned();
        let job: Job = Box::new(move |conn: &mut Conn| {
            Box::pin(run_statement(conn, sql, signal, start_sender, pages))
        });
        self.jobs.send(job).map_err(|_| connection_lost(None))?;
        // The query timeout is the limit for the start of the result only.
        let stream = match self.wait(start, self.deadline()).await?? {
            Start::Rows(columns) => SqlServerStream {
                columns: Some(columns),
                pages: Some(page_sender),
                done: None,
            },
            Start::Done(completion) => SqlServerStream {
                columns: None,
                pages: None,
                done: Some(completion),
            },
        };
        Ok(Box::new(stream))
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        let rows = self.rows(catalog::SCHEMAS_QUERY, Vec::new()).await?;
        Ok(catalog::schemas(&rows))
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        let rows = self
            .rows(catalog::RELATIONS_QUERY, vec![schema.to_owned()])
            .await?;
        Ok(catalog::relations(&rows))
    }

    async fn relation_detail(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<RelationDetail, QueryError> {
        let names = vec![schema.to_owned(), relation.to_owned()];
        let columns = self.rows(catalog::COLUMNS_QUERY, names.clone()).await?;
        if columns.is_empty() {
            return Err(QueryError::new(
                QueryErrorKind::Database,
                format!("The table [{schema}].[{relation}] does not exist."),
            ));
        }
        let indexes = self.rows(catalog::INDEXES_QUERY, names.clone()).await?;
        let keys = self.rows(catalog::KEYS_QUERY, names.clone()).await?;
        let foreign = self
            .rows(catalog::FOREIGN_KEYS_QUERY, names.clone())
            .await?;
        let checks = self.rows(catalog::CHECKS_QUERY, names).await?;
        Ok(catalog::detail(
            schema, relation, &columns, &indexes, &keys, &foreign, &checks,
        ))
    }

    async fn sample_statement(&self, schema: &str, relation: &str, limit: u32) -> String {
        catalog::sample_statement(schema, relation, limit)
    }

    async fn read_plan(&mut self, statement: &str, run: bool) -> Result<PlanText, QueryError> {
        let statement = explain::without_semicolon(statement).to_owned();
        let option = if run {
            "STATISTICS XML"
        } else {
            "SHOWPLAN_XML"
        };
        let shown = format!("SET {option} ON;\n{statement};\nSET {option} OFF;");
        let text = self
            .with_conn(move |conn, mut signal| {
                Box::pin(async move { explain::run(conn, &mut signal, option, &statement).await })
            })
            .await?;
        Ok(PlanText {
            plan: explain::plan(&text, run),
            text,
            statement: shown,
        })
    }

    async fn check_edit(&mut self, statement: &str, columns: &[String]) -> EditCheck {
        if self.read_only {
            return EditCheck::ReadOnly {
                reason: "The connection is read-only.".to_owned(),
            };
        }
        edit::check(self, statement, columns).await
    }

    async fn edit_statements(
        &mut self,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> Result<Vec<String>, QueryError> {
        changes
            .iter()
            .map(|change| edit::plan(target, change).map(|planned| planned.display() + ";"))
            .collect()
    }

    async fn apply_edits(&mut self, target: &EditTarget, changes: &[RowChange]) -> EditOutcome {
        if self.read_only {
            return EditOutcome::Failed {
                change: None,
                error: edit::change_error("The connection is read-only."),
                committed: Vec::new(),
            };
        }
        edit::commit(self, target, changes).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_only_connection_runs_only_reads() {
        assert!(is_read("SELECT TOP 5 * FROM [t]"));
        assert!(is_read("WITH a AS (SELECT 1 AS x) SELECT x FROM a"));
        assert!(!is_read("SELECT * INTO copy FROM t"));
        assert!(!is_read("WITH a AS (SELECT 1 AS x) DELETE FROM t"));
        assert!(!is_read("EXEC sp_who"));
        assert!(!is_read("DECLARE @a int = 1; SELECT @a"));
        // A name in brackets is not a word.
        assert!(is_read("SELECT [update] FROM t"));
    }
}

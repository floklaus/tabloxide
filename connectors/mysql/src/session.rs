//! One MySQL session: it runs statements, reads the catalog, reads plans, and
//! commits the changes of the grid.

use crate::value::{self, ResultColumn};
use crate::worker::{self, Job, StopReason, Stopper, connection_lost};
use crate::{catalog, edit, explain};
use async_trait::async_trait;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Params};
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::sql::{Dialect, first_keyword_in};
use tabloxide_core::{
    CancelHandle, Column, Completion, EditCheck, EditOutcome, EditTarget, MAX_STATEMENT_MESSAGES,
    Page, PlanText, QueryError, QueryErrorKind, RelationDetail, RelationInfo, ResultStream, Row,
    RowChange, SchemaInfo, ServerInfo, Session,
};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

/// The first words of the statements that only read. A read-only connection runs
/// only these statements. The server also refuses each change in a read-only
/// session.
const READ_WORDS: [&str; 10] = [
    "select", "with", "show", "explain", "describe", "desc", "values", "table", "use", "help",
];

/// The message of a result with more than one result set, for example of `CALL`.
const MORE_RESULTS: &str =
    "The statement returned more than one result. The grid shows the first one.";

/// `true` if the statement only reads.
fn is_read(statement: &str) -> bool {
    first_keyword_in(statement, Dialect::Mysql)
        .is_some_and(|word| READ_WORDS.contains(&word.as_str()))
}

/// Reads the warnings of the last statement, as messages.
async fn warnings(conn: &mut Conn) -> Vec<String> {
    let rows: Vec<(String, u32, String)> = conn.query("SHOW WARNINGS").await.unwrap_or_default();
    rows.into_iter()
        .take(MAX_STATEMENT_MESSAGES)
        .map(|(level, code, message)| format!("{level} {code}: {message}"))
        .collect()
}

/// The start of a result.
enum Start {
    /// The statement returns rows. The pages come later.
    Rows(Vec<ResultColumn>),
    /// The statement is complete and returns no rows.
    Done(Completion),
}

/// A request of the next page.
struct PageRequest {
    max_rows: usize,
    reply: oneshot::Sender<Result<Page, QueryError>>,
}

/// Reads the rest of a result and returns `true` if it had more result sets.
async fn finish(
    result: mysql_async::QueryResult<'_, 'static, mysql_async::TextProtocol>,
) -> Result<bool, mysql_async::Error> {
    let has_more = !result.is_empty();
    result.drop_result().await?;
    Ok(has_more)
}

/// The job of one statement. It sends the start of the result, and then reads one
/// page for each request, until the result ends or the stream closes.
async fn run_statement(
    conn: &mut Conn,
    sql: String,
    stopper: Arc<Stopper>,
    start: oneshot::Sender<Result<Start, QueryError>>,
    mut pages: mpsc::Receiver<PageRequest>,
) {
    let mut result = match conn.query_iter(sql.as_str()).await {
        Ok(result) => result,
        Err(error) => {
            let _ = start.send(Err(stopper.query_error(&error, &sql)));
            return;
        }
    };
    let columns: Vec<ResultColumn> = result
        .columns_ref()
        .iter()
        .map(value::result_column)
        .collect();
    if columns.is_empty() {
        let affected_rows = result.affected_rows();
        let info = result.info().into_owned();
        let warning_count = result.warnings();
        let has_more = match finish(result).await {
            Ok(has_more) => has_more,
            Err(error) => {
                let _ = start.send(Err(stopper.query_error(&error, &sql)));
                return;
            }
        };
        let mut messages: Vec<String> = Some(info)
            .filter(|text| !text.is_empty())
            .into_iter()
            .collect();
        if has_more {
            messages.push(MORE_RESULTS.to_owned());
        }
        if warning_count > 0 {
            messages.extend(warnings(conn).await);
        }
        let _ = start.send(Ok(Start::Done(Completion {
            affected_rows,
            messages,
        })));
        return;
    }
    if start.send(Ok(Start::Rows(columns.clone()))).is_err() {
        let _ = stopper.stop(StopReason::Cancel).await;
        let _ = result.drop_result().await;
        return;
    }
    let mut total_rows = 0_u64;
    loop {
        let Some(request) = pages.recv().await else {
            // The stream closed before the end. The rest of the rows stays on the
            // server until the statement stops.
            let _ = stopper.stop(StopReason::Cancel).await;
            let _ = result.drop_result().await;
            return;
        };
        let mut rows = Vec::new();
        let mut is_end = false;
        while rows.len() < request.max_rows.max(1) {
            match result.next().await {
                Ok(Some(row)) => rows.push(value::row_text(row, &columns)),
                Ok(None) => {
                    is_end = true;
                    break;
                }
                Err(error) => {
                    let _ = request.reply.send(Err(stopper.query_error(&error, &sql)));
                    let _ = result.drop_result().await;
                    return;
                }
            }
        }
        total_rows += rows.len() as u64;
        if !is_end {
            if request.reply.send(Ok(Page { rows, end: None })).is_err() {
                let _ = stopper.stop(StopReason::Cancel).await;
                let _ = result.drop_result().await;
                return;
            }
            continue;
        }
        let warning_count = result.warnings();
        let mut messages = Vec::new();
        match finish(result).await {
            Ok(true) => messages.push(MORE_RESULTS.to_owned()),
            Ok(false) => {}
            Err(error) => {
                let _ = request.reply.send(Err(stopper.query_error(&error, &sql)));
                return;
            }
        }
        if warning_count > 0 {
            messages.extend(warnings(conn).await);
        }
        let _ = request.reply.send(Ok(Page {
            rows,
            end: Some(Completion {
                affected_rows: total_rows,
                messages,
            }),
        }));
        return;
    }
}

/// Cancels the active statement of a session.
struct MysqlCancel(Arc<Stopper>);

#[async_trait]
impl CancelHandle for MysqlCancel {
    async fn cancel(&self) -> Result<(), QueryError> {
        self.0.stop(StopReason::Cancel).await
    }
}

pub struct MysqlSession {
    jobs: mpsc::UnboundedSender<Job>,
    info: ServerInfo,
    read_only: bool,
    query_timeout: Option<Duration>,
    stopper: Arc<Stopper>,
}

impl MysqlSession {
    pub fn new(
        jobs: mpsc::UnboundedSender<Job>,
        info: ServerInfo,
        stopper: Stopper,
        read_only: bool,
        query_timeout_secs: Option<u32>,
    ) -> Self {
        Self {
            jobs,
            info,
            read_only,
            query_timeout: query_timeout_secs.map(|secs| Duration::from_secs(u64::from(secs))),
            stopper: Arc::new(stopper),
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.query_timeout.map(|timeout| Instant::now() + timeout)
    }

    /// `true` for a MariaDB server. Its plans have a different syntax.
    fn is_mariadb(&self) -> bool {
        self.info.version.starts_with("MariaDB")
    }

    /// Waits for the answer of a job. At the end of the query timeout, the session
    /// stops the statement and waits for the job to end.
    async fn wait<T>(
        &self,
        receiver: oneshot::Receiver<T>,
        deadline: Option<Instant>,
    ) -> Result<T, QueryError> {
        let mut receiver = receiver;
        if let Some(deadline) = deadline {
            tokio::select! {
                answer = &mut receiver => return answer.map_err(|_| connection_lost(None)),
                () = tokio::time::sleep_until(deadline) => {
                    let _ = self.stopper.stop(StopReason::Timeout).await;
                }
            }
        }
        receiver.await.map_err(|_| connection_lost(None))
    }

    /// Runs a statement of the connector with parameters and reads all its rows as
    /// text.
    pub(crate) async fn rows(
        &self,
        sql: &str,
        params: Vec<String>,
    ) -> Result<Vec<Row>, QueryError> {
        self.stopper.reset();
        let text = sql.to_owned();
        let stopper = Arc::clone(&self.stopper);
        let receiver = worker::send(&self.jobs, move |conn: &mut Conn| {
            Box::pin(async move {
                let params = if params.is_empty() {
                    Params::Empty
                } else {
                    Params::from(params)
                };
                let rows: Result<Vec<mysql_async::Row>, _> = conn.exec(text.as_str(), params).await;
                rows.map(|rows| rows.into_iter().map(value::plain_row).collect())
                    .map_err(|error| stopper.query_error(&error, &text))
            })
        })?;
        self.wait(receiver, self.deadline()).await?
    }

    /// Runs a job with the connection, in the query timeout.
    pub(crate) async fn with_conn<T, F>(&self, job: F) -> Result<T, QueryError>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(
                &'c mut Conn,
                Arc<Stopper>,
            )
                -> futures_util::future::BoxFuture<'c, Result<T, QueryError>>
            + Send
            + 'static,
    {
        self.stopper.reset();
        let stopper = Arc::clone(&self.stopper);
        let receiver = worker::send(&self.jobs, move |conn: &mut Conn| job(conn, stopper))?;
        self.wait(receiver, self.deadline()).await?
    }

    /// The first text cell of each row of a plan statement.
    async fn plan_rows(&self, sql: &str) -> Result<String, QueryError> {
        let rows = self.text_rows(sql).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Runs a statement in the text protocol and reads all its rows.
    async fn text_rows(&self, sql: &str) -> Result<Vec<Row>, QueryError> {
        let text = sql.to_owned();
        self.with_conn(move |conn, stopper| {
            Box::pin(async move {
                let rows: Result<Vec<mysql_async::Row>, _> = conn.query(text.as_str()).await;
                rows.map(|rows| rows.into_iter().map(value::plain_row).collect())
                    .map_err(|error| stopper.query_error(&error, &text))
            })
        })
        .await
    }
}

/// The result of one statement. It reads a page from the connection task only when
/// the core needs it.
struct MysqlStream {
    columns: Option<Vec<Column>>,
    /// `None` after the end of the result.
    pages: Option<mpsc::Sender<PageRequest>>,
    /// The completion of a statement without rows.
    done: Option<Completion>,
}

#[async_trait]
impl ResultStream for MysqlStream {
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
        match answer.await {
            Ok(Ok(page)) => {
                if page.end.is_some() {
                    self.pages = None;
                }
                Ok(page)
            }
            Ok(Err(error)) => {
                self.pages = None;
                Err(error)
            }
            Err(_) => {
                self.pages = None;
                Err(connection_lost(None))
            }
        }
    }

    async fn close(self: Box<Self>) {
        // The drop of the sender tells the job to stop the statement.
    }
}

#[async_trait]
impl Session for MysqlSession {
    fn server_info(&self) -> &ServerInfo {
        &self.info
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::new(MysqlCancel(Arc::clone(&self.stopper)))
    }

    async fn execute(&mut self, statement: &str) -> Result<Box<dyn ResultStream>, QueryError> {
        if self.read_only && !is_read(statement) {
            return Err(QueryError::new(
                QueryErrorKind::Database,
                "The connection is read-only. It runs only statements that read data.",
            ));
        }
        self.stopper.reset();
        let (start_sender, start) = oneshot::channel();
        let (page_sender, pages) = mpsc::channel(1);
        let sql = statement.to_owned();
        let stopper = Arc::clone(&self.stopper);
        let job: Job = Box::new(move |conn: &mut Conn| {
            Box::pin(run_statement(conn, sql, stopper, start_sender, pages))
        });
        self.jobs.send(job).map_err(|_| connection_lost(None))?;
        // The query timeout is the limit for the start of the result only. After it,
        // the user decides when the next page comes.
        let stream = match self.wait(start, self.deadline()).await?? {
            Start::Rows(columns) => MysqlStream {
                columns: Some(columns.into_iter().map(|column| column.column).collect()),
                pages: Some(page_sender),
                done: None,
            },
            Start::Done(completion) => MysqlStream {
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
                format!("The table `{schema}`.`{relation}` does not exist."),
            ));
        }
        let indexes = self.rows(catalog::INDEXES_QUERY, names.clone()).await?;
        let constraints = self.rows(catalog::CONSTRAINTS_QUERY, names.clone()).await?;
        // Old servers have no table of the check constraints.
        let checks = match self.rows(catalog::CHECKS_QUERY, names).await {
            Ok(rows) => rows,
            Err(error) if error.kind == QueryErrorKind::Database => Vec::new(),
            Err(error) => return Err(error),
        };
        Ok(catalog::detail(
            relation,
            &columns,
            &indexes,
            &constraints,
            &checks,
        ))
    }

    async fn sample_statement(&self, schema: &str, relation: &str, limit: u32) -> String {
        catalog::sample_statement(schema, relation, limit)
    }

    async fn read_plan(&mut self, statement: &str, run: bool) -> Result<PlanText, QueryError> {
        let statement = explain::without_semicolon(statement);
        if self.is_mariadb() {
            let shown = if run {
                format!("ANALYZE FORMAT=JSON {statement}")
            } else {
                format!("EXPLAIN FORMAT=JSON {statement}")
            };
            let text = self.plan_rows(&shown).await?;
            return Ok(PlanText {
                text,
                statement: shown,
                plan: None,
            });
        }
        let shown = if run {
            format!("EXPLAIN ANALYZE {statement}")
        } else {
            format!("EXPLAIN FORMAT=TREE {statement}")
        };
        let text = self.plan_rows(&shown).await?;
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
        assert!(is_read("SELECT 1"));
        assert!(is_read("-- c\nshow tables"));
        assert!(is_read("WITH a AS (SELECT 1) SELECT * FROM a"));
        assert!(!is_read("SET SESSION transaction_read_only = OFF"));
        assert!(!is_read("INSERT INTO t VALUES (1)"));
        assert!(!is_read("# comment\nDELETE FROM t"));
    }
}

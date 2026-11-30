//! One Neo4j session: it runs Cypher statements and reads the catalog.
//!
//! Each statement is a transaction of its own (auto-commit). The session and an open
//! result share the Bolt connection. The core runs one statement at a time.

use crate::bolt::{Bolt, BoltError, Failure, Response};
use crate::edit::{self, Node};
use crate::packstream::{Value, map};
use crate::{catalog, commit, edit_check, explain, value};
use async_trait::async_trait;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::{
    CancelHandle, Column, Completion, EditCheck, EditOutcome, EditTarget, MAX_STATEMENT_MESSAGES,
    Page, PlanText, QueryError, QueryErrorKind, RelationDetail, RelationInfo, ResultStream,
    RowChange, SchemaInfo, ServerInfo, Session,
};
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

/// The rows of the first request of a result. Their types give the column types.
const FIRST_PULL: i64 = 1000;
/// The smallest number of rows of a later request.
const PULL_SIZE: i64 = 1000;
/// The longest wait for the answer to a RESET after a cancel. After it, the
/// connection is broken.
const RESET_LIMIT: Duration = Duration::from_secs(5);

/// The counters of the summary of a statement that changed data, with their text.
const COUNTERS: [(&str, &str, &str); 12] = [
    ("nodes-created", "node created", "nodes created"),
    ("nodes-deleted", "node deleted", "nodes deleted"),
    (
        "relationships-created",
        "relationship created",
        "relationships created",
    ),
    (
        "relationships-deleted",
        "relationship deleted",
        "relationships deleted",
    ),
    ("properties-set", "property set", "properties set"),
    ("labels-added", "label added", "labels added"),
    ("labels-removed", "label removed", "labels removed"),
    ("indexes-added", "index added", "indexes added"),
    ("indexes-removed", "index removed", "indexes removed"),
    ("constraints-added", "constraint added", "constraints added"),
    (
        "constraints-removed",
        "constraint removed",
        "constraints removed",
    ),
    ("system-updates", "system update", "system updates"),
];

pub(crate) fn cancelled() -> QueryError {
    QueryError::new(QueryErrorKind::Cancelled, "The statement was cancelled.")
}

pub(crate) fn timed_out() -> QueryError {
    QueryError::new(
        QueryErrorKind::Timeout,
        "The statement did not end in the query timeout of the connection.",
    )
}

fn unknown_answer(answer: &impl std::fmt::Debug) -> QueryError {
    QueryError::new(
        QueryErrorKind::Other,
        format!("The server gave an answer that the connector does not know: {answer:?}"),
    )
}

pub(crate) fn connection_lost(error: &BoltError) -> QueryError {
    QueryError {
        detail: Some(error.to_string()),
        ..QueryError::new(
            QueryErrorKind::ConnectionLost,
            "The connection to the server closed.",
        )
    }
}

/// Reads the position of an error in the statement, in characters. Neo4j gives it as
/// `(line 2, column 8 (offset: 14))`.
fn position(message: &str, statement: &str) -> Option<u32> {
    // The other lines of the message show the statement. The position is at the end
    // of the first line, after the text of the error, which can have the same words.
    let message = message.lines().next().unwrap_or_default();
    let number_after = |label: &str| -> Option<usize> {
        let rest = &message[message.rfind(label)? + label.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let line = number_after("line ")?;
    let column = number_after("column ")?;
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

/// Maps the failure of a statement to a query error.
pub(crate) fn query_error(failure: &Failure, statement: &str) -> QueryError {
    let code = failure.code.as_str();
    // The first line is the message. The other lines show the statement with a mark.
    let (message, rest) = failure
        .message
        .split_once('\n')
        .map_or((failure.message.as_str(), ""), |(first, rest)| {
            (first, rest)
        });
    let (kind, message, hint) = if code == "Neo.ClientError.Statement.AccessMode" {
        (
            QueryErrorKind::Database,
            "The connection is read-only. It runs only statements that read data.",
            None,
        )
    } else if code.starts_with("Neo.ClientError.Transaction.TransactionTimedOut") {
        (QueryErrorKind::Timeout, message, None)
    } else if code == "Neo.ClientError.Transaction.Terminated" {
        (QueryErrorKind::Cancelled, message, None)
    } else if code.starts_with("Neo.ClientError.Security.") {
        (
            QueryErrorKind::Database,
            message,
            Some("Check the permissions of the user of the connection."),
        )
    } else {
        (QueryErrorKind::Database, message, None)
    };
    let detail = if code == "Neo.ClientError.Statement.AccessMode" {
        Some(failure.message.clone())
    } else {
        Some(rest.trim_end().to_owned()).filter(|text| !text.is_empty())
    };
    QueryError {
        kind,
        message: message.to_owned(),
        detail,
        hint: hint.map(str::to_owned),
        code: Some(code.to_owned()).filter(|code| !code.is_empty()),
        position: position(&failure.message, statement),
    }
}

/// The messages of a summary: the counters of a change, and the warnings.
fn summary_messages(summary: &Value) -> Vec<String> {
    let mut messages = Vec::new();
    if let Some(stats) = summary.get("stats") {
        let parts: Vec<String> = COUNTERS
            .iter()
            .filter_map(|(key, one, many)| {
                let count = stats.get(key)?.as_int()?;
                (count > 0).then(|| format!("{count} {}", if count == 1 { one } else { many }))
            })
            .collect();
        if !parts.is_empty() {
            messages.push(format!("{}.", parts.join(", ")));
        }
    }
    // Bolt 5.6 and newer have `statuses`. Older versions have `notifications`.
    for status in summary
        .get("statuses")
        .and_then(Value::as_list)
        .unwrap_or_default()
    {
        let severity = status
            .get("diagnostic_record")
            .and_then(|record| record.get("_severity"))
            .and_then(Value::as_str);
        if severity == Some("WARNING")
            && let Some(text) = status.get("status_description").and_then(Value::as_str)
        {
            messages.push(text.to_owned());
        }
    }
    for notification in summary
        .get("notifications")
        .and_then(Value::as_list)
        .unwrap_or_default()
    {
        let text = |key: &str| {
            notification
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        if text("severity") == "WARNING" {
            messages.push(
                format!("{} {}", text("title"), text("description"))
                    .trim()
                    .to_owned(),
            );
        }
    }
    messages.truncate(MAX_STATEMENT_MESSAGES);
    messages
}

/// The number of changes of a statement: the sum of its counters.
fn changes(summary: &Value) -> u64 {
    let Some(stats) = summary.get("stats") else {
        return 0;
    };
    COUNTERS
        .iter()
        .filter_map(|(key, ..)| stats.get(key)?.as_int())
        .map(|count| u64::try_from(count).unwrap_or(0))
        .sum()
}

/// The stop conditions of one statement: a cancel, and the end of the query timeout.
pub(crate) struct Limits {
    signal: watch::Receiver<u64>,
    deadline: Option<Instant>,
}

#[derive(Debug)]
pub(crate) enum Stop {
    Cancelled,
    TimedOut,
}

impl Limits {
    /// Runs `operation` until it completes, a cancel comes, or the timeout ends.
    pub(crate) async fn guard<T>(&mut self, operation: impl Future<Output = T>) -> Result<T, Stop> {
        let deadline = self.deadline;
        let limit = async {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            // An error tells that the session is gone. Then the statement stops too.
            _ = self.signal.changed() => Err(Stop::Cancelled),
            result = operation => Ok(result),
            () = limit => Err(Stop::TimedOut),
        }
    }
}

/// The connection, and if a result has rows on the server.
pub(crate) struct Connection {
    pub(crate) bolt: Bolt,
    /// `true` while the server has rows of a result. The next statement must end it
    /// first.
    pub(crate) is_streaming: bool,
}

impl Connection {
    /// Makes the connection ready for a new statement.
    ///
    /// - A request whose answer did not come, for example after a page request that
    ///   the service stopped, gets a RESET. The server undoes the statement.
    /// - A result that still has rows on the server gets DISCARD. It keeps its
    ///   changes. If the server refuses the DISCARD, for example because it ended
    ///   the transaction, a RESET follows.
    pub(crate) async fn end_result(&mut self) -> Result<(), BoltError> {
        if self.bolt.pending() > 0 {
            self.is_streaming = false;
            return self.bolt.reset().await;
        }
        if self.is_streaming {
            self.is_streaming = false;
            self.bolt.discard();
            self.bolt.flush().await?;
            if !matches!(self.bolt.finish().await?, Response::Success(_)) {
                self.bolt.reset().await?;
            }
        }
        Ok(())
    }

    /// Stops the statement that runs, after a cancel or a timeout. The server undoes
    /// its changes. If the server does not answer, the connection is broken.
    pub(crate) async fn stop(&mut self) {
        self.is_streaming = false;
        if tokio::time::timeout(RESET_LIMIT, self.bolt.reset())
            .await
            .is_err()
        {
            self.bolt.goodbye().await;
        }
    }

    /// Reads the answers of a request for rows: the records, then the last answer.
    async fn read_rows(&mut self, rows: &mut VecDeque<Vec<Value>>) -> Result<Response, BoltError> {
        loop {
            match self.bolt.read().await? {
                Response::Record(values) => rows.push_back(values),
                last => return Ok(last),
            }
        }
    }
}

/// Cancels the active statement of a session.
struct Neo4jCancel(Arc<watch::Sender<u64>>);

#[async_trait]
impl CancelHandle for Neo4jCancel {
    async fn cancel(&self) -> Result<(), QueryError> {
        self.0
            .send_modify(|generation| *generation = generation.wrapping_add(1));
        Ok(())
    }
}

pub struct Neo4jSession {
    connection: Arc<Mutex<Connection>>,
    info: ServerInfo,
    database: Option<String>,
    read_only: bool,
    query_timeout: Option<Duration>,
    cancel: Arc<watch::Sender<u64>>,
}

impl Neo4jSession {
    pub fn new(
        bolt: Bolt,
        info: ServerInfo,
        database: Option<String>,
        read_only: bool,
        query_timeout_secs: Option<u32>,
    ) -> Self {
        Self {
            connection: Arc::new(Mutex::new(Connection {
                bolt,
                is_streaming: false,
            })),
            info,
            database,
            read_only,
            query_timeout: query_timeout_secs.map(|secs| Duration::from_secs(u64::from(secs))),
            cancel: Arc::new(watch::channel(0).0),
        }
    }

    fn limits(&self) -> Limits {
        Limits {
            signal: self.cancel.subscribe(),
            deadline: self.query_timeout.map(|timeout| Instant::now() + timeout),
        }
    }

    /// The extra data of a statement: the database and the access mode.
    ///
    /// The query timeout is not the transaction timeout of the server: the server
    /// counts the time between two pages too. The connector applies the timeout to
    /// the start of a result, and stops a statement with RESET.
    fn extra(&self) -> Value {
        let mut extra = Vec::new();
        if let Some(database) = &self.database {
            extra.push(("db".to_owned(), Value::from(database.as_str())));
        }
        if self.read_only {
            extra.push(("mode".to_owned(), Value::from("r")));
        }
        Value::Map(extra.into_iter().collect())
    }

    /// Runs a statement of the connector and reads all its rows. For the small
    /// results of the catalog and of the plans. Returns the rows and the summary.
    async fn query(
        &self,
        statement: &str,
        parameters: Value,
    ) -> Result<(Vec<Vec<Value>>, Value), QueryError> {
        self.query_with(statement, parameters, true).await
    }

    /// Like [`Self::query`]. Without `keep_rows`, the rows do not stay in memory, for
    /// example the rows of PROFILE.
    async fn query_with(
        &self,
        statement: &str,
        parameters: Value,
        keep_rows: bool,
    ) -> Result<(Vec<Vec<Value>>, Value), QueryError> {
        let mut limits = self.limits();
        let mut connection = self.connection.lock().await;
        let result = limits
            .guard(async {
                connection.end_result().await?;
                connection.bolt.run(statement, parameters, self.extra());
                connection.bolt.pull(-1);
                connection.bolt.flush().await?;
                let mut rows = VecDeque::new();
                let first = connection.bolt.read().await?;
                let last = loop {
                    match connection.bolt.read().await? {
                        Response::Record(values) if keep_rows => rows.push_back(values),
                        Response::Record(_) => {}
                        last => break last,
                    }
                };
                Ok::<_, BoltError>((first, last, rows))
            })
            .await;
        match result {
            Err(stop) => {
                connection.stop().await;
                Err(match stop {
                    Stop::Cancelled => cancelled(),
                    Stop::TimedOut => timed_out(),
                })
            }
            Ok(Err(error)) => Err(connection_lost(&error)),
            Ok(Ok((first, last, rows))) => match (first, last) {
                (Response::Success(_), Response::Success(summary)) => {
                    Ok((rows.into_iter().collect(), summary))
                }
                (Response::Failure(failure), _) | (_, Response::Failure(failure)) => {
                    connection
                        .bolt
                        .reset()
                        .await
                        .map_err(|error| connection_lost(&error))?;
                    Err(query_error(&failure, statement))
                }
                // IGNORED, or an answer out of sequence: the server waits for a RESET.
                other => {
                    connection
                        .bolt
                        .reset()
                        .await
                        .map_err(|error| connection_lost(&error))?;
                    Err(unknown_answer(&other))
                }
            },
        }
    }

    /// Like [`Self::query`], but a failure of the server gives no rows. A cancel and
    /// a lost connection are errors.
    async fn optional_query(
        &self,
        statement: &str,
        parameters: Value,
    ) -> Result<Vec<Vec<Value>>, QueryError> {
        match self.query(statement, parameters).await {
            Ok((rows, _)) => Ok(rows),
            Err(error) if error.kind == QueryErrorKind::Database => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

#[async_trait]
impl Session for Neo4jSession {
    fn server_info(&self) -> &ServerInfo {
        &self.info
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::new(Neo4jCancel(Arc::clone(&self.cancel)))
    }

    async fn execute(&mut self, statement: &str) -> Result<Box<dyn ResultStream>, QueryError> {
        let mut limits = self.limits();
        let extra = self.extra();
        let connection = Arc::clone(&self.connection);
        let mut guard = connection.lock().await;
        if guard.bolt.is_broken() {
            return Err(connection_lost(&BoltError::Protocol(
                "the connection is broken".to_owned(),
            )));
        }
        let mut rows = VecDeque::new();
        let started = limits
            .guard(async {
                guard.end_result().await?;
                guard.bolt.run(statement, map([]), extra);
                guard.bolt.pull(FIRST_PULL);
                guard.bolt.flush().await?;
                let first = guard.bolt.read().await?;
                let last = guard.read_rows(&mut rows).await?;
                Ok::<_, BoltError>((first, last))
            })
            .await;
        let (first, last) = match started {
            Err(stop) => {
                guard.stop().await;
                return Err(match stop {
                    Stop::Cancelled => cancelled(),
                    Stop::TimedOut => timed_out(),
                });
            }
            Ok(Err(error)) => return Err(connection_lost(&error)),
            Ok(Ok(answers)) => answers,
        };
        let fields = match (&first, &last) {
            (Response::Failure(failure), _) | (_, Response::Failure(failure)) => {
                guard
                    .bolt
                    .reset()
                    .await
                    .map_err(|error| connection_lost(&error))?;
                return Err(query_error(failure, statement));
            }
            (Response::Success(meta), Response::Success(_)) => meta
                .get("fields")
                .and_then(Value::as_list)
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            other => {
                let error = unknown_answer(&other);
                guard
                    .bolt
                    .reset()
                    .await
                    .map_err(|error| connection_lost(&error))?;
                return Err(error);
            }
        };
        let Response::Success(pull) = last else {
            unreachable!("checked above")
        };
        let has_more = pull.get("has_more") == Some(&Value::Boolean(true));
        guard.is_streaming = has_more;
        drop(guard);
        let columns = (!fields.is_empty()).then(|| {
            let first_rows: Vec<Vec<Value>> = rows.iter().cloned().collect();
            value::columns(&fields, &first_rows)
        });
        // The query timeout is the limit for the start of a result only. After it,
        // the user decides when the next page comes.
        limits.deadline = None;
        Ok(Box::new(Neo4jStream {
            connection,
            columns,
            rows,
            has_more,
            summary: (!has_more).then_some(pull),
            total_rows: 0,
            limits,
            statement: statement.to_owned(),
        }))
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        Ok(catalog::schemas())
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        let Some(statement) = catalog::relations_query(schema) else {
            return Ok(Vec::new());
        };
        let (rows, _) = self.query(statement, map([])).await?;
        Ok(catalog::relations(&rows))
    }

    async fn relation_detail(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<RelationDetail, QueryError> {
        let names = match self
            .query(
                &catalog::properties_query(schema, relation),
                catalog::name_parameter(relation),
            )
            .await
        {
            Ok((rows, _)) => rows,
            // A server before Neo4j 5.13 has no `valueType()`.
            Err(error) if error.kind == QueryErrorKind::Database => {
                self.query(
                    &catalog::property_names_query(schema, relation),
                    catalog::name_parameter(relation),
                )
                .await?
                .0
            }
            Err(error) => return Err(error),
        };
        let parameters = || {
            map([
                ("entity", Value::from(catalog::entity(schema))),
                ("name", Value::from(relation)),
            ])
        };
        let rows = catalog::DetailRows {
            properties: names,
            // Not each user can read the indexes and the constraints.
            indexes: self
                .optional_query(catalog::INDEXES_QUERY, parameters())
                .await?,
            constraints: self
                .optional_query(catalog::CONSTRAINTS_QUERY, parameters())
                .await?,
            patterns: if schema == catalog::RELATIONSHIPS {
                self.optional_query(
                    &catalog::patterns_query(relation),
                    catalog::name_parameter(relation),
                )
                .await?
            } else {
                Vec::new()
            },
        };
        Ok(catalog::detail(schema, relation, &rows))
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
        edit_check::check(statement, columns)
    }

    async fn edit_statements(
        &mut self,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> Result<Vec<String>, QueryError> {
        // The types of the changed properties come from the current nodes.
        let ids: Vec<Value> = changes
            .iter()
            .filter_map(|change| match change {
                RowChange::Update { key, .. } => edit::key_id(target, key).ok().map(Value::String),
                _ => None,
            })
            .collect();
        let mut current = HashMap::new();
        if !ids.is_empty() {
            let (rows, _) = self
                .query(
                    "MATCH (v) WHERE elementId(v) IN $ids RETURN v",
                    map([("ids", Value::List(ids))]),
                )
                .await?;
            for node in rows.iter().filter_map(|row| Node::from_value(row.first()?)) {
                current.insert(node.id.clone(), node);
            }
        }
        changes
            .iter()
            .map(|change| {
                let node = match change {
                    RowChange::Update { key, .. } => edit::key_id(target, key)
                        .ok()
                        .and_then(|id| current.get(&id)),
                    _ => None,
                };
                // The review shows each statement with its end mark.
                edit::plan(target, change, node).map(|planned| planned.display() + ";")
            })
            .collect()
    }

    async fn apply_edits(&mut self, target: &EditTarget, changes: &[RowChange]) -> EditOutcome {
        if self.read_only {
            return commit::read_only_outcome();
        }
        let mut limits = self.limits();
        let extra = self.extra();
        let mut connection = self.connection.lock().await;
        connection
            .commit_changes(&mut limits, extra, target, changes)
            .await
    }

    async fn read_plan(&mut self, statement: &str, run: bool) -> Result<PlanText, QueryError> {
        let statement = statement.trim().trim_end_matches(';').trim_end();
        let prefix = if run { "PROFILE " } else { "EXPLAIN " };
        let shown = format!("{prefix}{statement}");
        let (_, summary) = self
            .query_with(&shown, map([]), false)
            .await
            .map_err(|error| QueryError {
                // The position counts in the statement without the prefix.
                position: error
                    .position
                    .and_then(|at| at.checked_sub(prefix.len() as u32)),
                ..error
            })?;
        let key = if run { "profile" } else { "plan" };
        let Some(plan) = summary.get(key) else {
            return Err(QueryError::new(
                QueryErrorKind::Other,
                "The server gave no plan for the statement.",
            ));
        };
        Ok(PlanText {
            text: explain::original(plan),
            statement: shown.clone(),
            plan: explain::plan(plan, run),
        })
    }
}

/// The result of one statement. It asks the server for more rows only when a page
/// needs them.
struct Neo4jStream {
    connection: Arc<Mutex<Connection>>,
    columns: Option<Vec<Column>>,
    /// The rows that came and are not on a page yet.
    rows: VecDeque<Vec<Value>>,
    /// `true` while the server has more rows.
    has_more: bool,
    /// The summary of the statement, after its last row.
    summary: Option<Value>,
    total_rows: u64,
    limits: Limits,
    statement: String,
}

impl Neo4jStream {
    /// Asks the server for the next rows.
    async fn fetch(&mut self, count: i64) -> Result<(), QueryError> {
        let mut connection = self.connection.lock().await;
        // A page request that stopped before its end leaves answers open. The rows of
        // the result are then not complete.
        if connection.bolt.pending() > 0 || !connection.is_streaming {
            self.has_more = false;
            connection
                .end_result()
                .await
                .map_err(|error| connection_lost(&error))?;
            return Err(QueryError::new(
                QueryErrorKind::Other,
                "The result stopped before its end. Run the statement again.",
            ));
        }
        let mut rows = VecDeque::new();
        let fetched = self
            .limits
            .guard(async {
                connection.bolt.pull(count.max(PULL_SIZE));
                connection.bolt.flush().await?;
                connection.read_rows(&mut rows).await
            })
            .await;
        self.rows.extend(rows);
        match fetched {
            Err(stop) => {
                self.has_more = false;
                connection.stop().await;
                Err(match stop {
                    Stop::Cancelled => cancelled(),
                    Stop::TimedOut => timed_out(),
                })
            }
            Ok(Err(error)) => {
                self.has_more = false;
                Err(connection_lost(&error))
            }
            Ok(Ok(Response::Success(meta))) => {
                self.has_more = meta.get("has_more") == Some(&Value::Boolean(true));
                connection.is_streaming = self.has_more;
                if !self.has_more {
                    self.summary = Some(meta);
                }
                Ok(())
            }
            Ok(Ok(Response::Failure(failure))) => {
                self.has_more = false;
                connection.is_streaming = false;
                connection
                    .bolt
                    .reset()
                    .await
                    .map_err(|error| connection_lost(&error))?;
                Err(query_error(&failure, &self.statement))
            }
            Ok(Ok(other)) => {
                self.has_more = false;
                connection.is_streaming = false;
                connection
                    .bolt
                    .reset()
                    .await
                    .map_err(|error| connection_lost(&error))?;
                Err(unknown_answer(&other))
            }
        }
    }

    fn completion(&self) -> Completion {
        let summary = self.summary.as_ref();
        let affected_rows = if self.columns.is_some() {
            self.total_rows
        } else {
            summary.map_or(0, changes)
        };
        Completion {
            affected_rows,
            messages: summary.map(summary_messages).unwrap_or_default(),
        }
    }
}

#[async_trait]
impl ResultStream for Neo4jStream {
    fn columns(&self) -> Option<&[Column]> {
        self.columns.as_deref()
    }

    async fn next_page(&mut self, max_rows: usize) -> Result<Page, QueryError> {
        let max_rows = max_rows.max(1);
        let mut page = Vec::new();
        loop {
            while page.len() < max_rows {
                let Some(values) = self.rows.pop_front() else {
                    break;
                };
                page.push(value::row(&values));
            }
            if page.len() >= max_rows {
                self.total_rows += page.len() as u64;
                return Ok(Page {
                    rows: page,
                    end: None,
                });
            }
            if !self.has_more {
                self.total_rows += page.len() as u64;
                return Ok(Page {
                    rows: page,
                    end: Some(self.completion()),
                });
            }
            let wanted = i64::try_from(max_rows - page.len()).unwrap_or(PULL_SIZE);
            self.fetch(wanted).await?;
        }
    }

    async fn close(self: Box<Self>) {
        let mut connection = self.connection.lock().await;
        // `end_result` also handles a page request that stopped before its end.
        if (self.has_more || connection.bolt.pending() > 0)
            && connection.end_result().await.is_err()
        {
            connection.bolt.goodbye().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(code: &str, message: &str) -> Failure {
        Failure {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }

    #[test]
    fn a_syntax_error_has_its_position_and_the_marked_statement() {
        let statement = "RETURN 1 AS";
        let error = query_error(
            &failure(
                "Neo.ClientError.Statement.SyntaxError",
                "Invalid input '': expected an identifier (line 1, column 12 (offset: 11))\n\"RETURN 1 AS\"\n            ^",
            ),
            statement,
        );

        assert_eq!(error.kind, QueryErrorKind::Database);
        assert_eq!(
            error.message,
            "Invalid input '': expected an identifier (line 1, column 12 (offset: 11))"
        );
        assert_eq!(error.position, Some(12));
        assert_eq!(
            error.code.as_deref(),
            Some("Neo.ClientError.Statement.SyntaxError")
        );
        assert!(error.detail.unwrap().contains('^'));
    }

    #[test]
    fn the_position_counts_the_lines_before_it() {
        assert_eq!(
            position("(line 2, column 3 (offset: 9))", "MATCH (n)\nRETURN x"),
            Some(13)
        );
        assert_eq!(position("no position", "x"), None);
    }

    #[test]
    fn the_kind_of_an_error_comes_from_its_code() {
        let kind = |code: &str| query_error(&failure(code, "text"), "x").kind;

        assert_eq!(
            kind("Neo.ClientError.Transaction.TransactionTimedOutClientConfiguration"),
            QueryErrorKind::Timeout
        );
        assert_eq!(
            kind("Neo.ClientError.Transaction.Terminated"),
            QueryErrorKind::Cancelled
        );
        assert_eq!(
            kind("Neo.ClientError.Statement.EntityNotFound"),
            QueryErrorKind::Database
        );
        let read_only = query_error(
            &failure(
                "Neo.ClientError.Statement.AccessMode",
                "Writing in read access mode not allowed.",
            ),
            "CREATE (n)",
        );
        assert!(read_only.message.contains("read-only"));
        assert!(
            read_only
                .detail
                .unwrap()
                .contains("Writing in read access mode")
        );
    }

    #[test]
    fn the_summary_of_a_change_has_its_counters_and_its_warnings() {
        let summary = map([
            (
                "stats",
                map([
                    ("nodes-created", Value::Integer(2)),
                    ("relationships-created", Value::Integer(1)),
                    ("properties-set", Value::Integer(10)),
                    ("contains-updates", Value::Boolean(true)),
                ]),
            ),
            (
                "statuses",
                Value::List(vec![
                    map([
                        ("gql_status", Value::from("00000")),
                        (
                            "status_description",
                            Value::from("note: successful completion"),
                        ),
                    ]),
                    map([
                        ("gql_status", Value::from("01N50")),
                        (
                            "status_description",
                            Value::from("warn: label does not exist."),
                        ),
                        (
                            "diagnostic_record",
                            map([("_severity", Value::from("WARNING"))]),
                        ),
                    ]),
                ]),
            ),
        ]);

        assert_eq!(
            summary_messages(&summary),
            [
                "2 nodes created, 1 relationship created, 10 properties set.",
                "warn: label does not exist."
            ]
        );
        assert_eq!(changes(&summary), 13);
        assert!(summary_messages(&map([])).is_empty());
    }

    #[test]
    fn an_older_server_gives_its_warnings_as_notifications() {
        let summary = map([(
            "notifications",
            Value::List(vec![map([
                ("severity", Value::from("WARNING")),
                (
                    "title",
                    Value::from("This query builds a cartesian product."),
                ),
                ("description", Value::from("Connect the patterns.")),
            ])]),
        )]);

        assert_eq!(
            summary_messages(&summary),
            ["This query builds a cartesian product. Connect the patterns."]
        );
    }

    #[tokio::test]
    async fn a_cancel_stops_a_wait_before_the_answer() {
        let (sender, signal) = watch::channel(0_u64);
        let mut limits = Limits {
            signal,
            deadline: None,
        };
        sender.send_modify(|generation| *generation += 1);

        let result = limits.guard(std::future::pending::<()>()).await;

        assert!(matches!(result, Err(Stop::Cancelled)));
    }

    #[tokio::test]
    async fn the_query_timeout_stops_a_wait() {
        let (_sender, signal) = watch::channel(0_u64);
        let mut limits = Limits {
            signal,
            deadline: Some(Instant::now() + Duration::from_millis(20)),
        };

        let result = limits.guard(std::future::pending::<()>()).await;

        assert!(matches!(result, Err(Stop::TimedOut)));
    }
}

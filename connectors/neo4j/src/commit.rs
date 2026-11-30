//! The commit of the changes of nodes. All changes run in one explicit
//! transaction. A failure, a cancel, and the end of the query timeout undo each
//! change with a RESET.

use crate::bolt::{BoltError, Failure, Response};
use crate::edit::{self, Node, Planned};
use crate::packstream::{Value, map};
use crate::session::{
    Connection, Limits, Stop, cancelled, connection_lost, query_error, timed_out,
};
use tabloxide_core::{EditOutcome, EditTarget, QueryError, QueryErrorKind, Row, RowChange};

/// Why a commit stopped.
enum CommitError {
    /// The connection failed.
    Bolt(BoltError),
    /// A change, or the start or the end of the transaction, failed. The position
    /// is the change.
    Change(Option<usize>, Box<QueryError>),
}

impl CommitError {
    fn change(position: Option<usize>, error: QueryError) -> Self {
        Self::Change(position, Box::new(error))
    }
}

impl From<BoltError> for CommitError {
    fn from(error: BoltError) -> Self {
        Self::Bolt(error)
    }
}

/// The rows and the summary of one statement, or its failure.
type Answer = Result<(Vec<Vec<Value>>, Value), Failure>;

fn unknown(answer: &impl std::fmt::Debug) -> Failure {
    Failure {
        code: String::new(),
        message: format!("The server gave an answer that the connector does not know: {answer:?}"),
    }
}

impl Connection {
    /// Runs one statement in the transaction and reads all its rows.
    async fn statement(&mut self, planned: &Planned) -> Result<Answer, BoltError> {
        let (text, parameters) = planned.cypher();
        self.bolt.run(&text, parameters, map([]));
        self.bolt.pull(-1);
        self.bolt.flush().await?;
        let first = self.bolt.read().await?;
        let mut rows = Vec::new();
        let last = loop {
            match self.bolt.read().await? {
                Response::Record(values) => rows.push(values),
                last => break last,
            }
        };
        Ok(match (first, last) {
            (Response::Success(_), Response::Success(summary)) => Ok((rows, summary)),
            (Response::Failure(failure), _) | (_, Response::Failure(failure)) => Err(failure),
            other => Err(unknown(&other)),
        })
    }

    /// Sends one request without rows, for example BEGIN, and reads its answer.
    async fn request(&mut self) -> Result<Result<(), Failure>, BoltError> {
        self.bolt.flush().await?;
        Ok(match self.bolt.read().await? {
            Response::Success(_) => Ok(()),
            Response::Failure(failure) => Err(failure),
            other => Err(unknown(&other)),
        })
    }

    /// The current node of an update.
    async fn current_node(
        &mut self,
        target: &EditTarget,
        key: &[String],
        index: usize,
    ) -> Result<Node, CommitError> {
        let id =
            edit::key_id(target, key).map_err(|error| CommitError::change(Some(index), error))?;
        let (rows, _) = self
            .statement(&edit::read_statement(&id))
            .await?
            .map_err(|failure| CommitError::change(Some(index), query_error(&failure, "")))?;
        rows.first()
            .and_then(|row| row.first())
            .and_then(Node::from_value)
            .ok_or_else(|| CommitError::change(Some(index), edit::missing_node()))
    }

    /// Checks that the node of a delete has no relationships.
    async fn check_links(
        &mut self,
        target: &EditTarget,
        key: &[String],
        index: usize,
    ) -> Result<(), CommitError> {
        let failed = |error: QueryError| CommitError::change(Some(index), error);
        let id = edit::key_id(target, key).map_err(failed)?;
        let (rows, _) = self
            .statement(&edit::links_statement(&id))
            .await?
            .map_err(|failure| failed(query_error(&failure, "")))?;
        match rows
            .first()
            .and_then(|row| row.first())
            .and_then(Value::as_int)
        {
            None => Err(failed(edit::missing_node())),
            Some(0) => Ok(()),
            Some(count) => Err(failed(edit::has_links(count))),
        }
    }

    /// Runs one change and returns the row after it.
    async fn change(
        &mut self,
        target: &EditTarget,
        change: &RowChange,
        index: usize,
    ) -> Result<Option<Row>, CommitError> {
        let failed = |error: QueryError| CommitError::change(Some(index), error);
        let current = match change {
            RowChange::Update { key, .. } => Some(self.current_node(target, key, index).await?),
            RowChange::Delete { key } => {
                self.check_links(target, key, index).await?;
                None
            }
            RowChange::Insert { .. } => None,
        };
        let planned = edit::plan(target, change, current.as_ref()).map_err(failed)?;
        let (rows, summary) = self
            .statement(&planned)
            .await?
            .map_err(|failure| failed(query_error(&failure, "")))?;
        if matches!(change, RowChange::Delete { .. }) {
            let deleted = summary
                .get("stats")
                .and_then(|stats| stats.get("nodes-deleted"))
                .and_then(Value::as_int);
            return if deleted == Some(1) {
                Ok(None)
            } else {
                Err(failed(edit::missing_node()))
            };
        }
        match rows.as_slice() {
            [row] => Ok(Some(edit::row(target, row.first().unwrap_or(&Value::Null)))),
            _ => Err(failed(edit::missing_node())),
        }
    }

    /// Runs the transaction: BEGIN, each change, COMMIT.
    async fn transaction(
        &mut self,
        extra: Value,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> Result<Vec<Option<Row>>, CommitError> {
        self.end_result().await?;
        self.bolt.begin(extra);
        self.request()
            .await?
            .map_err(|failure| CommitError::change(None, query_error(&failure, "")))?;
        let mut rows = Vec::with_capacity(changes.len());
        for (index, change) in changes.iter().enumerate() {
            rows.push(self.change(target, change, index).await?);
        }
        self.bolt.commit();
        self.request()
            .await?
            .map_err(|failure| CommitError::change(None, query_error(&failure, "")))?;
        Ok(rows)
    }

    /// Commits the changes in one transaction. After a failure, no change stays.
    pub(crate) async fn commit_changes(
        &mut self,
        limits: &mut Limits,
        extra: Value,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> EditOutcome {
        let fail = |change: Option<usize>, error: QueryError| EditOutcome::Failed {
            change: change.and_then(|index| u32::try_from(index).ok()),
            error,
            committed: Vec::new(),
        };
        if self.bolt.is_broken() {
            return fail(
                None,
                connection_lost(&BoltError::Protocol("the connection is broken".to_owned())),
            );
        }
        match limits.guard(self.transaction(extra, target, changes)).await {
            Ok(Ok(rows)) => EditOutcome::Committed { rows },
            Ok(Err(CommitError::Bolt(error))) => fail(None, connection_lost(&error)),
            Ok(Err(CommitError::Change(change, error))) => {
                let error = *error;
                // The RESET ends the transaction and undoes each change.
                if let Err(reset) = self.bolt.reset().await {
                    return fail(
                        change,
                        QueryError {
                            detail: Some(reset.to_string()),
                            ..error
                        },
                    );
                }
                fail(change, error)
            }
            Err(stop) => {
                self.stop().await;
                fail(
                    None,
                    match stop {
                        Stop::Cancelled => cancelled(),
                        Stop::TimedOut => timed_out(),
                    },
                )
            }
        }
    }
}

/// The error of a commit on a read-only connection.
#[must_use]
pub fn read_only_outcome() -> EditOutcome {
    EditOutcome::Failed {
        change: None,
        error: QueryError::new(QueryErrorKind::Database, "The connection is read-only."),
        committed: Vec::new(),
    }
}

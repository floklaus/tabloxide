//! The commit of the changes of documents. It runs as a task with owned values,
//! because its driver calls borrow a client session.

use crate::connect::query_error;
use crate::edit;
use crate::session::{TIMEOUT_GRACE, cancel_signal, cancelled};
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::ReturnDocument;
use mongodb::{Client, ClientSession, Collection};
use std::future::IntoFuture;
use std::time::Duration;
use tabloxide_core::{EditOutcome, EditTarget, QueryError, QueryErrorKind, Row, RowChange};
use tokio::sync::watch;

/// One commit, with the cancel signal and the query timeout of its session.
pub struct Commit {
    client: Client,
    cancel: watch::Receiver<u64>,
    query_timeout: Option<Duration>,
}

impl Commit {
    pub fn new(
        client: Client,
        cancel: watch::Receiver<u64>,
        query_timeout: Option<Duration>,
    ) -> Self {
        Self {
            client,
            cancel,
            query_timeout,
        }
    }

    /// Runs `operation` until it completes, a cancel comes, or the timeout ends.
    async fn guard<T>(
        &self,
        operation: futures_util::future::BoxFuture<'_, Result<T, mongodb::error::Error>>,
    ) -> Result<T, QueryError> {
        let signal = cancel_signal(self.cancel.clone());
        let limit = async {
            match self.query_timeout {
                Some(timeout) => tokio::time::sleep(timeout + TIMEOUT_GRACE).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            result = operation => result.map_err(|error| query_error(&error)),
            () = signal => Err(cancelled()),
            () = limit => Err(QueryError::new(
                QueryErrorKind::Timeout,
                "The change did not end in the query timeout of the connection.",
            )),
        }
    }

    /// Finds the one document of a key text.
    async fn find_one_by_key(
        &self,
        collection: &Collection<Document>,
        session: &mut ClientSession,
        key: &[String],
    ) -> Result<Document, QueryError> {
        let mut cursor = self
            .guard(Box::pin(
                collection
                    .find(edit::key_filter(key))
                    .limit(2)
                    .session(&mut *session)
                    .into_future(),
            ))
            .await?;
        let mut found: Vec<Document> = Vec::new();
        while let Some(document) = self
            .guard(Box::pin(async {
                cursor.next(&mut *session).await.transpose()
            }))
            .await?
        {
            found.push(document);
        }
        match found.len() {
            1 => Ok(found.remove(0)),
            count => Err(edit::count_error(count)),
        }
    }

    /// Runs one change and returns the row after it.
    async fn apply_change(
        &self,
        target: &EditTarget,
        collection: &Collection<Document>,
        session: &mut ClientSession,
        change: &RowChange,
    ) -> Result<Option<Row>, QueryError> {
        match change {
            RowChange::Update { key, cells } => {
                let current = self.find_one_by_key(collection, session, key).await?;
                let set = edit::set_document(target, &current, cells)?;
                let id = current.get(edit::ID).cloned().unwrap_or(Bson::Null);
                let changed = self
                    .guard(Box::pin(
                        collection
                            .find_one_and_update(doc! { edit::ID: id }, doc! { "$set": set })
                            .return_document(ReturnDocument::After)
                            .session(&mut *session)
                            .into_future(),
                    ))
                    .await?
                    .ok_or_else(|| edit::count_error(0))?;
                Ok(Some(edit::row(&target.columns, &changed)))
            }
            RowChange::Delete { key } => {
                let current = self.find_one_by_key(collection, session, key).await?;
                let id = current.get(edit::ID).cloned().unwrap_or(Bson::Null);
                let deleted = self
                    .guard(Box::pin(
                        collection
                            .delete_one(doc! { edit::ID: id })
                            .session(&mut *session)
                            .into_future(),
                    ))
                    .await?;
                if deleted.deleted_count == 1 {
                    Ok(None)
                } else {
                    Err(edit::count_error(0))
                }
            }
            RowChange::Insert { cells } => {
                let document = edit::new_document(target, cells)?;
                let inserted = self
                    .guard(Box::pin(
                        collection
                            .insert_one(document)
                            .session(&mut *session)
                            .into_future(),
                    ))
                    .await?;
                let stored = self
                    .guard(Box::pin(
                        collection
                            .find_one(doc! { edit::ID: inserted.inserted_id })
                            .session(&mut *session)
                            .into_future(),
                    ))
                    .await?
                    .ok_or_else(|| edit::count_error(0))?;
                Ok(Some(edit::row(&target.columns, &stored)))
            }
        }
    }

    /// Runs one change after the other. In a transaction, a failure undoes each
    /// change. Without a transaction, the changes before a failure stay.
    pub async fn apply_all(&self, target: &EditTarget, changes: &[RowChange]) -> EditOutcome {
        let fail = |change: Option<usize>, error: QueryError, committed: Vec<Option<Row>>| {
            EditOutcome::Failed {
                change: change.and_then(|index| u32::try_from(index).ok()),
                error,
                committed,
            }
        };
        let mut session = match self
            .guard(Box::pin(self.client.start_session().into_future()))
            .await
        {
            Ok(session) => session,
            Err(error) => return fail(None, error, Vec::new()),
        };
        if target.is_atomic
            && let Err(error) = self
                .guard(Box::pin(session.start_transaction().into_future()))
                .await
        {
            return fail(None, error, Vec::new());
        }
        let collection = self
            .client
            .database(&target.schema)
            .collection::<Document>(&target.table);
        let mut rows: Vec<Option<Row>> = Vec::with_capacity(changes.len());
        for (index, change) in changes.iter().enumerate() {
            match self
                .apply_change(target, &collection, &mut session, change)
                .await
            {
                Ok(row) => rows.push(row),
                Err(error) if target.is_atomic => {
                    // The cause of the failure is more important than a failed abort.
                    let _ = self
                        .guard(Box::pin(session.abort_transaction().into_future()))
                        .await;
                    return fail(Some(index), error, Vec::new());
                }
                Err(error) => return fail(Some(index), error, rows),
            }
        }
        if target.is_atomic
            && let Err(error) = self
                .guard(Box::pin(session.commit_transaction().into_future()))
                .await
        {
            return fail(None, error, Vec::new());
        }
        EditOutcome::Committed { rows }
    }
}

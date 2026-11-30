//! A session and its cancel handle.

use crate::connect::Notices;
use crate::stream::PgStream;
use crate::{columns, error, introspect, tls};
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use tabloxide_core::{
    CancelHandle, EditCheck, EditDialect, EditOutcome, EditTarget, PlanText, QueryError,
    QueryErrorKind, RelationDetail, RelationInfo, ResultStream, RowChange, SchemaInfo, ServerInfo,
    Session, TlsMode, read_explain_json,
};
use tokio_postgres::{CancelToken, Client, NoTls};

/// Sends a cancel request on a new connection, as the PostgreSQL protocol specifies.
pub(crate) struct PgCancel {
    token: CancelToken,
    tls_mode: TlsMode,
}

#[async_trait]
impl CancelHandle for PgCancel {
    async fn cancel(&self) -> Result<(), QueryError> {
        let result = match self.tls_mode {
            TlsMode::Disable => self.token.cancel_query(NoTls).await,
            mode => {
                let connector = tls::connector(mode)
                    .map_err(|e| QueryError::new(QueryErrorKind::Other, e.detail))?;
                self.token.cancel_query(connector).await
            }
        };
        result.map_err(|e| error::map_query_error(&e))
    }
}

pub(crate) struct PgSession {
    client: Client,
    notices: Notices,
    info: ServerInfo,
    cancel: Arc<PgCancel>,
    query_timeout: Option<Duration>,
}

impl PgSession {
    pub(crate) fn new(
        client: Client,
        notices: Notices,
        info: ServerInfo,
        tls_mode: TlsMode,
        query_timeout: Option<Duration>,
    ) -> Self {
        let cancel = Arc::new(PgCancel {
            token: client.cancel_token(),
            tls_mode,
        });
        Self {
            client,
            notices,
            info,
            cancel,
            query_timeout,
        }
    }
}

#[async_trait]
impl Session for PgSession {
    fn server_info(&self) -> &ServerInfo {
        &self.info
    }

    fn cancel_handle(&self) -> Arc<dyn CancelHandle> {
        Arc::clone(&self.cancel) as Arc<dyn CancelHandle>
    }

    async fn execute(&mut self, statement: &str) -> Result<Box<dyn ResultStream>, QueryError> {
        let types = columns::column_types(&self.client, statement).await;
        // The messages before this point are not about this statement.
        self.notices.take();
        let messages = self
            .client
            .simple_query_raw(statement)
            .await
            .map_err(|e| error::map_query_error(&e))?;
        let cancel = Arc::clone(&self.cancel) as Arc<dyn CancelHandle>;
        let notices = self.notices.clone();
        let stream = PgStream::start(messages, types, cancel, notices, self.query_timeout).await?;
        Ok(Box::new(stream))
    }

    async fn schemas(&mut self) -> Result<Vec<SchemaInfo>, QueryError> {
        introspect::schemas(&self.client).await
    }

    async fn relations(&mut self, schema: &str) -> Result<Vec<RelationInfo>, QueryError> {
        introspect::relations(&self.client, schema).await
    }

    async fn relation_detail(
        &mut self,
        schema: &str,
        relation: &str,
    ) -> Result<RelationDetail, QueryError> {
        introspect::relation_detail(&self.client, schema, relation).await
    }

    async fn sample_statement(&self, schema: &str, relation: &str, limit: u32) -> String {
        introspect::sample_statement(schema, relation, limit)
    }

    async fn check_edit(&mut self, statement: &str, columns: &[String]) -> EditCheck {
        tabloxide_core::check_edit(self, EditDialect::Postgres, statement, columns).await
    }

    async fn edit_statements(
        &mut self,
        target: &EditTarget,
        changes: &[RowChange],
    ) -> Result<Vec<String>, QueryError> {
        // The review shows each statement with its end mark.
        tabloxide_core::edit_statements(EditDialect::Postgres, target, changes)
            .map(|statements| statements.into_iter().map(|text| text + ";").collect())
    }

    async fn apply_edits(&mut self, target: &EditTarget, changes: &[RowChange]) -> EditOutcome {
        tabloxide_core::apply_edits(self, EditDialect::Postgres, target, changes).await
    }

    async fn read_plan(&mut self, statement: &str, run: bool) -> Result<PlanText, QueryError> {
        let explain = explain_statement(statement, run);
        let text = read_explain_json(self, &explain).await?;
        Ok(plan_text(text, explain))
    }
}

/// Makes the plan of the JSON text of `EXPLAIN`. If the text is not a plan, the
/// common form is `None` and the UI shows only the text.
fn plan_text(text: String, statement: String) -> PlanText {
    PlanText {
        plan: crate::plan::read_plan_json(&text),
        text,
        statement,
    }
}

/// The `EXPLAIN` statement that gives the plan of `statement` as JSON. With `run`,
/// the database runs the statement and measures it.
fn explain_statement(statement: &str, run: bool) -> String {
    let options = if run {
        "EXPLAIN (ANALYZE, VERBOSE, BUFFERS, FORMAT JSON) "
    } else {
        "EXPLAIN (VERBOSE, FORMAT JSON) "
    };
    format!("{options}{statement}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_text_has_the_plan_in_the_common_form() {
        let text = include_str!("plan/fixtures/postgres-analyze.json").to_owned();

        let plan_text = plan_text(text.clone(), "EXPLAIN".to_owned());

        assert_eq!(plan_text.text, text);
        let plan = plan_text.plan.expect("the plan must be in the common form");
        assert!(plan.is_measured);
        assert_eq!(plan.root.operation, "Sort");
    }

    #[test]
    fn a_text_that_is_not_a_plan_has_no_common_form() {
        assert!(
            plan_text("{}".to_owned(), "EXPLAIN".to_owned())
                .plan
                .is_none()
        );
    }
}

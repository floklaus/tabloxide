//! The query languages that the core knows. The guardrails stay in the core, so the
//! core must read the statements of each language.

use crate::sql::{self, Dialect, Risk, Span};
use crate::{cypher, mongo};
use serde::{Deserialize, Serialize};

/// The query language of a database engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "kebab-case")]
pub enum QueryLanguage {
    /// SQL of PostgreSQL, DuckDB, and InfluxDB 3.
    #[default]
    Sql,
    /// SQL of MySQL and MariaDB.
    SqlMysql,
    /// Transact-SQL of Microsoft SQL Server.
    SqlTsql,
    /// SQL and PL/SQL of Oracle Database.
    SqlOracle,
    /// The subset of the MongoDB shell syntax in `crate::mongo`.
    MongodbShell,
    /// The language of graph databases such as Neo4j, in `crate::cypher`.
    Cypher,
    /// A language that this version of the application does not know. Each statement
    /// needs a confirmation, and the history does not record it.
    #[serde(other)]
    Unknown,
}

impl QueryLanguage {
    /// Returns the language for its name in the connector protocol.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "sql" => Self::Sql,
            "sql-mysql" => Self::SqlMysql,
            "sql-tsql" => Self::SqlTsql,
            "sql-oracle" => Self::SqlOracle,
            "mongodb-shell" => Self::MongodbShell,
            "cypher" => Self::Cypher,
            _ => Self::Unknown,
        }
    }

    /// Returns the name of the language in the connector protocol.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Sql => "sql",
            Self::SqlMysql => "sql-mysql",
            Self::SqlTsql => "sql-tsql",
            Self::SqlOracle => "sql-oracle",
            Self::MongodbShell => "mongodb-shell",
            Self::Cypher => "cypher",
            Self::Unknown => "unknown",
        }
    }

    /// Returns the SQL dialect of the language, or `None` for a language that is not SQL.
    #[must_use]
    pub fn sql_dialect(self) -> Option<Dialect> {
        match self {
            Self::Sql => Some(Dialect::Standard),
            Self::SqlMysql => Some(Dialect::Mysql),
            Self::SqlTsql => Some(Dialect::SqlServer),
            Self::SqlOracle => Some(Dialect::Oracle),
            Self::MongodbShell | Self::Cypher | Self::Unknown => None,
        }
    }

    /// Returns `true` for each dialect of SQL.
    #[must_use]
    pub fn is_sql(self) -> bool {
        self.sql_dialect().is_some()
    }

    /// Returns the statements of `text` in sequence.
    #[must_use]
    pub fn split(self, text: &str) -> Vec<Span> {
        match (self, self.sql_dialect()) {
            (_, Some(dialect)) => sql::split_statements_in(text, dialect),
            (Self::MongodbShell, None) => mongo::split_statements(text),
            (Self::Cypher, None) => cypher::split_statements(text),
            _ => whole_text(text).into_iter().collect(),
        }
    }

    /// Returns the statement at the byte offset `offset` (the cursor position).
    ///
    /// When the cursor is between two statements, the result is the statement before
    /// the cursor on the same line, or else the next statement.
    #[must_use]
    pub fn statement_at(self, text: &str, offset: usize) -> Option<Span> {
        sql::span_at(text, &self.split(text), offset)
    }

    /// Returns the risk of a destructive statement, or `None` for a different statement.
    #[must_use]
    pub fn classify_risk(self, statement: &str) -> Option<Risk> {
        match (self, self.sql_dialect()) {
            (_, Some(dialect)) => sql::classify_risk_in(statement, dialect),
            (Self::MongodbShell, None) => mongo::classify_risk(statement),
            (Self::Cypher, None) => cypher::classify_risk(statement),
            _ => Some(Risk::Unchecked),
        }
    }

    /// Returns `true` if the result of `statement` can stay open for paged reads.
    #[must_use]
    pub fn is_pageable(self, statement: &str) -> bool {
        match (self, self.sql_dialect()) {
            (_, Some(dialect)) => sql::is_pageable_in(statement, dialect),
            (Self::MongodbShell, None) => mongo::is_pageable(statement),
            (Self::Cypher, None) => cypher::is_pageable(statement),
            _ => false,
        }
    }

    /// Returns `true` if `statement` can contain a password.
    #[must_use]
    pub fn can_contain_password(self, statement: &str) -> bool {
        match (self, self.sql_dialect()) {
            (_, Some(dialect)) => sql::can_contain_password_in(statement, dialect),
            (Self::MongodbShell, None) => mongo::can_contain_password(statement),
            (Self::Cypher, None) => cypher::can_contain_password(statement),
            _ => true,
        }
    }
}

/// The text without the white space at its start and its end, or `None` if the text is empty.
fn whole_text(text: &str) -> Option<Span> {
    let start = text.len() - text.trim_start().len();
    let end = text.trim_end().len();
    (start < end).then_some(Span { start, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_and_write_without_a_change() {
        for language in [
            QueryLanguage::Sql,
            QueryLanguage::SqlMysql,
            QueryLanguage::SqlTsql,
            QueryLanguage::SqlOracle,
            QueryLanguage::MongodbShell,
            QueryLanguage::Cypher,
        ] {
            assert_eq!(QueryLanguage::from_name(language.name()), language);
            let json = format!("\"{}\"", language.name());
            let read: QueryLanguage = serde_json::from_str(&json).unwrap();
            assert_eq!(read, language);
        }
        assert_eq!(QueryLanguage::from_name("gremlin"), QueryLanguage::Unknown);
        let read: QueryLanguage = serde_json::from_str("\"gremlin\"").unwrap();
        assert_eq!(read, QueryLanguage::Unknown);
    }

    #[test]
    fn an_unknown_language_is_one_statement_that_needs_a_confirmation() {
        let text = "  MATCH (n)\nRETURN n;  ";

        let spans = QueryLanguage::Unknown.split(text);

        assert_eq!(spans, vec![Span { start: 2, end: 21 }]);
        assert_eq!(
            QueryLanguage::Unknown.classify_risk("x"),
            Some(Risk::Unchecked)
        );
        assert!(QueryLanguage::Unknown.can_contain_password("x"));
        assert!(!QueryLanguage::Unknown.is_pageable("x"));
    }

    #[test]
    fn cypher_has_its_own_splitter_and_its_own_check() {
        let text = "MATCH (n) DETACH DELETE n;\nMATCH (n) RETURN n";
        let cypher = QueryLanguage::Cypher;

        let spans = cypher.split(text);

        assert_eq!(spans.len(), 2);
        assert_eq!(
            cypher.classify_risk(&text[spans[0].start..spans[0].end]),
            Some(Risk::DeleteWithoutWhere)
        );
        assert!(cypher.is_pageable(&text[spans[1].start..spans[1].end]));
        assert!(cypher.can_contain_password("ALTER USER a SET PASSWORD 'b'"));
        assert_eq!(cypher.statement_at(text, 30), Some(spans[1]));
    }

    #[test]
    fn each_language_uses_its_own_splitter() {
        let text = "db.a.find()\ndb.b.find()";

        assert_eq!(QueryLanguage::Sql.split(text).len(), 1);
        assert_eq!(QueryLanguage::MongodbShell.split(text).len(), 2);
        assert_eq!(
            QueryLanguage::MongodbShell.statement_at(text, 14),
            Some(Span { start: 12, end: 23 })
        );
    }

    #[test]
    fn each_sql_dialect_splits_with_its_own_rules() {
        let text = "SELECT `a;b` FROM t; SELECT 2";

        assert_eq!(QueryLanguage::SqlMysql.split(text).len(), 2);
        assert_eq!(QueryLanguage::Sql.split(text).len(), 3);
        assert!(QueryLanguage::SqlTsql.is_sql());
        assert!(!QueryLanguage::Cypher.is_sql());
        assert_eq!(
            QueryLanguage::SqlOracle.sql_dialect(),
            Some(Dialect::Oracle)
        );
    }
}

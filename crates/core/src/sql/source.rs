//! Finds the one table that a simple `SELECT` reads. The grid can change the rows
//! of such a result, because each row is one row of that table.

use super::Dialect;
use super::lexer::{Token, TokenKind, tokenize_in};

/// A name of the statement, as the statement writes it, without the quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlName {
    pub text: String,
    /// `true` if the name is in quotes (`""`, backticks, or `[ ]`). Then its case is
    /// exact.
    pub is_quoted: bool,
}

impl SqlName {
    /// The name as PostgreSQL stores it: a name without quotes in ASCII lower case.
    #[must_use]
    pub fn folded(&self) -> String {
        if self.is_quoted {
            self.text.clone()
        } else {
            self.text.to_ascii_lowercase()
        }
    }
}

/// The table of a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSource {
    /// `None` if the statement does not name the schema.
    pub schema: Option<SqlName>,
    pub table: SqlName,
}

/// Why the rows of a statement cannot change in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceIssue {
    /// The statement is not a `SELECT` or a `TABLE` statement.
    NotSelect,
    /// The statement reads more than one table, or no table.
    NotOneTable,
    /// A column of the select list is an expression or has an alias.
    Expression,
    /// The statement groups, combines, or removes rows.
    Grouped,
}

impl SourceIssue {
    /// The cause for the user.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::NotSelect => "Only the result of a SELECT statement can change.",
            Self::NotOneTable => "The statement must read one table, without a join.",
            Self::Expression => {
                "Each column of the statement must be a column of the table, without an alias."
            }
            Self::Grouped => {
                "The statement groups or combines rows. Each row must be one row of the table."
            }
        }
    }
}

/// The words after the table that can start the rest of a simple `SELECT`.
const TAIL_WORDS: &[&str] = &["where", "order", "limit", "offset", "fetch", "for"];

/// The words that make a result whose rows are not rows of one table.
const GROUP_WORDS: &[&str] = &[
    "group",
    "having",
    "union",
    "intersect",
    "except",
    "window",
    "qualify",
    "distinct",
    "pivot",
    "unpivot",
];

/// The words that cannot be an alias of the table without `AS`.
const NOT_ALIAS: &[&str] = &[
    "where",
    "order",
    "limit",
    "offset",
    "fetch",
    "for",
    "group",
    "having",
    "union",
    "intersect",
    "except",
    "window",
    "qualify",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "cross",
    "natural",
    "using",
    "tablesample",
    "sample",
];

struct Reader<'a> {
    sql: &'a str,
    dialect: Dialect,
    tokens: Vec<Token>,
    at: usize,
}

/// The text of a quoted identifier without its quotes, or `None` if `text` is not a
/// quoted identifier of `dialect`.
fn unquoted(text: &str, dialect: Dialect) -> Option<String> {
    let quotes: &[(char, char)] = match dialect {
        Dialect::Standard | Dialect::Oracle => &[('"', '"')],
        Dialect::Mysql => &[('`', '`')],
        Dialect::SqlServer => &[('"', '"'), ('[', ']')],
    };
    let (open, close) = quotes.iter().find(|(open, close)| {
        text.len() >= 2 && text.starts_with(*open) && text.ends_with(*close)
    })?;
    let inner = &text[open.len_utf8()..text.len() - close.len_utf8()];
    let doubled = format!("{close}{close}");
    Some(inner.replace(&doubled, &close.to_string()))
}

impl<'a> Reader<'a> {
    fn new(sql: &'a str, dialect: Dialect) -> Self {
        let mut tokens: Vec<Token> = tokenize_in(sql, dialect)
            .into_iter()
            .filter(|token| token.kind != TokenKind::Comment)
            .collect();
        while tokens
            .last()
            .is_some_and(|t| t.kind == TokenKind::Semicolon)
        {
            tokens.pop();
        }
        Self {
            sql,
            dialect,
            tokens,
            at: 0,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn text(&self, token: &Token) -> &'a str {
        &self.sql[token.start..token.end]
    }

    fn is_word(&self, word: &str) -> bool {
        self.peek()
            .is_some_and(|token| token.is_word(self.sql, word))
    }

    fn is_char(&self, char: &str) -> bool {
        self.peek()
            .is_some_and(|token| token.kind == TokenKind::Other && self.text(token) == char)
    }

    fn take_word(&mut self, word: &str) -> bool {
        let is = self.is_word(word);
        if is {
            self.at += 1;
        }
        is
    }

    fn take_char(&mut self, char: &str) -> bool {
        let is = self.is_char(char);
        if is {
            self.at += 1;
        }
        is
    }

    /// Reads a name: a word, or a quoted identifier of the dialect.
    fn name(&mut self) -> Option<SqlName> {
        let token = *self.peek()?;
        let text = self.text(&token);
        let name = match token.kind {
            TokenKind::Word => SqlName {
                text: text.to_owned(),
                is_quoted: false,
            },
            TokenKind::Quoted => SqlName {
                text: unquoted(text, self.dialect)?,
                is_quoted: true,
            },
            _ => return None,
        };
        self.at += 1;
        Some(name)
    }

    /// Reads `name`, `name.name`, `name.*`, or `*`, the forms of a column of the table.
    fn column(&mut self) -> bool {
        if self.take_char("*") {
            return true;
        }
        for _ in 0..3 {
            if self.name().is_none() {
                return false;
            }
            if !self.take_char(".") {
                return true;
            }
            if self.take_char("*") {
                return true;
            }
        }
        false
    }

    /// Skips `TOP n`, `TOP (n)`, `PERCENT`, and `WITH TIES` of SQL Server.
    fn skip_top(&mut self) {
        if self.dialect != Dialect::SqlServer || !self.take_word("top") {
            return;
        }
        if self.peek().is_some_and(|t| t.kind == TokenKind::OpenParen) {
            while let Some(token) = self.peek().copied() {
                self.at += 1;
                if token.kind == TokenKind::CloseParen {
                    break;
                }
            }
        } else if self.peek().is_some_and(|t| t.kind == TokenKind::Other) {
            self.at += 1;
        }
        self.take_word("percent");
        if self.is_word("with")
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|t| t.is_word(self.sql, "ties"))
        {
            self.at += 2;
        }
    }

    fn select_list(&mut self) -> Result<(), SourceIssue> {
        if self.is_word("distinct") {
            return Err(SourceIssue::Grouped);
        }
        self.take_word("all");
        self.skip_top();
        loop {
            if !self.column() {
                return Err(SourceIssue::Expression);
            }
            if self.take_char(",") {
                continue;
            }
            return if self.is_word("from") {
                Ok(())
            } else {
                Err(SourceIssue::Expression)
            };
        }
    }

    fn table(&mut self) -> Result<TableSource, SourceIssue> {
        let first = self.name().ok_or(SourceIssue::NotOneTable)?;
        if !self.take_char(".") {
            return Ok(TableSource {
                schema: None,
                table: first,
            });
        }
        let second = self.name().ok_or(SourceIssue::NotOneTable)?;
        // A name with three parts has the database first. The database must be
        // the database of the connection, which is not certain.
        if self.is_char(".") {
            return Err(SourceIssue::NotOneTable);
        }
        Ok(TableSource {
            schema: Some(first),
            table: second,
        })
    }

    fn alias(&mut self) {
        if self.take_word("as") {
            self.name();
            return;
        }
        let Some(token) = self.peek() else { return };
        let is_alias = match token.kind {
            TokenKind::Word => !NOT_ALIAS.iter().any(|word| token.is_word(self.sql, word)),
            TokenKind::Quoted => unquoted(self.text(token), self.dialect).is_some(),
            _ => false,
        };
        if is_alias {
            self.name();
        }
    }

    /// Checks the rest of the statement after the table.
    fn tail(&self) -> Result<(), SourceIssue> {
        let rest = &self.tokens[self.at..];
        let Some(first) = rest.first() else {
            return Ok(());
        };
        let mut depth = 0_usize;
        for token in rest {
            match token.kind {
                TokenKind::OpenParen => depth += 1,
                TokenKind::CloseParen => depth = depth.saturating_sub(1),
                TokenKind::Word
                    if depth == 0
                        && GROUP_WORDS.iter().any(|word| token.is_word(self.sql, word)) =>
                {
                    return Err(SourceIssue::Grouped);
                }
                _ => {}
            }
        }
        if TAIL_WORDS.iter().any(|word| first.is_word(self.sql, word)) {
            Ok(())
        } else {
            Err(SourceIssue::NotOneTable)
        }
    }
}

/// Returns the table of `statement` if each row of its result is one row of that
/// table. The statement must be `SELECT <columns> FROM <table>` with optional
/// `WHERE`, `ORDER BY`, `LIMIT`, `OFFSET`, and `FETCH`, or `TABLE <table>`. Each
/// column must be a plain column of the table or `*`, without an alias.
///
/// # Errors
///
/// Returns the cause if the statement has a different form.
pub fn table_source(statement: &str) -> Result<TableSource, SourceIssue> {
    table_source_in(statement, Dialect::Standard)
}

/// `table_source` for a statement of `dialect`. SQL Server also accepts `TOP`.
///
/// # Errors
///
/// Returns the cause if the statement has a different form.
pub fn table_source_in(statement: &str, dialect: Dialect) -> Result<TableSource, SourceIssue> {
    let mut reader = Reader::new(statement, dialect);
    if reader.take_word("table") {
        let source = reader.table()?;
        return if reader.peek().is_none() {
            Ok(source)
        } else {
            Err(SourceIssue::NotOneTable)
        };
    }
    if !reader.take_word("select") {
        return Err(SourceIssue::NotSelect);
    }
    reader.select_list()?;
    reader.take_word("from");
    if reader.take_word("only")
        || reader
            .peek()
            .is_some_and(|t| t.kind == TokenKind::OpenParen)
    {
        return Err(SourceIssue::NotOneTable);
    }
    let source = reader.table()?;
    reader.alias();
    reader.tail()?;
    Ok(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of a result as PostgreSQL stores them.
    fn folded(
        result: Result<TableSource, SourceIssue>,
    ) -> Result<(Option<String>, String), SourceIssue> {
        result.map(|source| {
            (
                source.schema.as_ref().map(SqlName::folded),
                source.table.folded(),
            )
        })
    }

    fn table(schema: Option<&str>, name: &str) -> Result<(Option<String>, String), SourceIssue> {
        Ok((schema.map(str::to_owned), name.to_owned()))
    }

    #[test]
    fn a_name_keeps_its_case_and_folds_only_ascii_letters() {
        let source = table_source("SELECT * FROM Shop.\"Order\"").unwrap();

        assert_eq!(source.table.text, "Order");
        assert!(source.table.is_quoted);
        assert_eq!(
            source.schema.as_ref().map(SqlName::folded).as_deref(),
            Some("shop")
        );
        assert_eq!(
            folded(table_source("SELECT * FROM Ärger")),
            table(None, "Ärger")
        );
    }

    #[test]
    fn a_simple_select_reads_one_table() {
        assert_eq!(
            folded(table_source("SELECT * FROM users")),
            table(None, "users")
        );
        assert_eq!(
            folded(table_source(
                "select id, name from public.users where id > 3 order by name limit 10;"
            )),
            table(Some("public"), "users")
        );
        assert_eq!(
            folded(table_source(
                "SELECT u.id, u.* FROM shop.\"Order Lines\" AS u"
            )),
            table(Some("shop"), "Order Lines")
        );
        assert_eq!(
            folded(table_source("SELECT * FROM Users u")),
            table(None, "users")
        );
        assert_eq!(
            folded(table_source("TABLE sales.orders")),
            table(Some("sales"), "orders")
        );
        assert_eq!(
            folded(table_source(
                "-- the first rows\nSELECT * FROM t OFFSET 5 FETCH FIRST 10 ROWS ONLY"
            )),
            table(None, "t")
        );
    }

    #[test]
    fn a_subquery_in_the_condition_is_allowed() {
        assert_eq!(
            folded(table_source(
                "SELECT * FROM t WHERE id IN (SELECT id FROM u GROUP BY id)"
            )),
            table(None, "t")
        );
    }

    #[test]
    fn a_doubled_quote_in_a_name_is_one_quote() {
        assert_eq!(
            folded(table_source("SELECT * FROM \"a\"\"b\"")),
            table(None, "a\"b")
        );
    }

    #[test]
    fn other_statements_are_not_editable() {
        assert_eq!(
            table_source("UPDATE t SET a = 1"),
            Err(SourceIssue::NotSelect)
        );
        assert_eq!(
            table_source("WITH x AS (SELECT 1) SELECT * FROM x"),
            Err(SourceIssue::NotSelect)
        );
        assert_eq!(table_source("SELECT 1"), Err(SourceIssue::Expression));
    }

    #[test]
    fn a_join_or_a_second_table_is_not_editable() {
        let issue = Err(SourceIssue::NotOneTable);
        assert_eq!(table_source("SELECT * FROM a, b"), issue);
        assert_eq!(table_source("SELECT * FROM a JOIN b ON a.id = b.id"), issue);
        assert_eq!(
            table_source("SELECT * FROM a LEFT JOIN b USING (id)"),
            issue
        );
        assert_eq!(table_source("SELECT * FROM (SELECT * FROM a) x"), issue);
        assert_eq!(table_source("SELECT * FROM db.s.t"), issue);
        assert_eq!(table_source("SELECT * FROM generate_series(1, 3)"), issue);
    }

    #[test]
    fn an_expression_or_an_alias_is_not_editable() {
        let issue = Err(SourceIssue::Expression);
        assert_eq!(table_source("SELECT price * 2 FROM t"), issue);
        assert_eq!(table_source("SELECT id AS key FROM t"), issue);
        assert_eq!(table_source("SELECT id key FROM t"), issue);
        assert_eq!(table_source("SELECT count(*) FROM t"), issue);
        assert_eq!(table_source("SELECT 'a' FROM t"), issue);
    }

    #[test]
    fn grouped_or_combined_rows_are_not_editable() {
        let issue = Err(SourceIssue::Grouped);
        assert_eq!(table_source("SELECT DISTINCT id FROM t"), issue);
        assert_eq!(table_source("SELECT id FROM t GROUP BY id"), issue);
        assert_eq!(
            table_source("SELECT id FROM t WHERE a = 1 UNION SELECT id FROM u"),
            issue
        );
    }

    #[test]
    fn each_dialect_has_its_quoted_names() {
        let mysql = table_source_in(
            "SELECT `id`, b FROM `shop`.`order` WHERE id = 1 LIMIT 5",
            Dialect::Mysql,
        )
        .unwrap();
        assert_eq!(mysql.schema.map(|name| name.text).as_deref(), Some("shop"));
        assert_eq!(mysql.table.text, "order");
        assert!(mysql.table.is_quoted);

        let server = table_source_in(
            "SELECT TOP (100) [Id], [a]]b] FROM [dbo].[My Table] t ORDER BY Id",
            Dialect::SqlServer,
        )
        .unwrap();
        assert_eq!(server.schema.map(|name| name.text).as_deref(), Some("dbo"));
        assert_eq!(server.table.text, "My Table");
        assert!(
            table_source_in(
                "SELECT TOP 5 PERCENT WITH TIES * FROM t ORDER BY a",
                Dialect::SqlServer
            )
            .is_ok()
        );

        let oracle = table_source_in(
            "SELECT * FROM \"HR\".EMPLOYEES FETCH FIRST 10 ROWS ONLY",
            Dialect::Oracle,
        )
        .unwrap();
        assert_eq!(oracle.table.text, "EMPLOYEES");

        // In MySQL, double quotes make a string, not a name.
        assert_eq!(
            table_source_in("SELECT \"a\" FROM t", Dialect::Mysql),
            Err(SourceIssue::Expression)
        );
    }
}

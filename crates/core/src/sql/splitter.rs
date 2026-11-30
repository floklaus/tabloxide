//! Splits a script into statements.

use super::Dialect;
use super::lexer::{Token, TokenKind, next_token};

/// The byte range of one statement in a script. The range does not contain the semicolon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Number of words at the start of a statement that can identify a routine definition.
const ROUTINE_PREFIX_WORDS: usize = 8;

/// How the splitter finds the end of a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// A semicolon outside of parentheses ends the statement.
    Plain,
    /// A routine body with `BEGIN ... END` blocks. A semicolon ends the statement only
    /// outside of the blocks.
    Routine,
    /// A PL/SQL block or a T-SQL batch. Only a separator line (`/` or `GO`) or the end
    /// of the text ends the statement. The semicolons are part of the statement.
    Block,
}

/// The last token of the statement that is not a comment, for the start of a MySQL
/// compound statement.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Previous {
    Nothing,
    Semicolon,
    Word(String),
    Other(u8),
}

/// State of the statement that the splitter reads.
struct Current {
    dialect: Dialect,
    /// First and last token that is not a comment.
    content: Option<(usize, usize)>,
    paren_depth: usize,
    /// Depth of `BEGIN ... END` blocks in the body of a routine.
    block_depth: usize,
    /// The first words outside of parentheses, in lower case.
    prefix: Vec<String>,
    mode: Mode,
    previous: Previous,
}

fn is_routine_word(word: &str) -> bool {
    word == "function" || word == "procedure"
}

/// The standard dialect: `CREATE [OR REPLACE] FUNCTION | PROCEDURE`.
fn standard_mode(words: &[String]) -> Mode {
    let is_routine = match words {
        [create, kind, ..] if create == "create" && is_routine_word(kind) => true,
        [create, or, replace, kind, ..] => {
            create == "create" && or == "or" && replace == "replace" && is_routine_word(kind)
        }
        _ => false,
    };
    if is_routine {
        Mode::Routine
    } else {
        Mode::Plain
    }
}

/// MySQL: `CREATE [OR REPLACE] [DEFINER = user] [AGGREGATE] PROCEDURE | FUNCTION |
/// TRIGGER | EVENT`.
fn mysql_mode(words: &[String]) -> Mode {
    if words.first().is_none_or(|word| word != "create") {
        return Mode::Plain;
    }
    let mut has_definer = false;
    for word in &words[1..] {
        match word.as_str() {
            "procedure" | "function" | "trigger" | "event" => return Mode::Routine,
            "or" | "replace" | "aggregate" => {}
            "definer" => has_definer = true,
            // The user name of `DEFINER = user@host` has one or two words.
            _ if has_definer
                && !["table", "view", "index", "as", "select"].contains(&word.as_str()) => {}
            _ => return Mode::Plain,
        }
    }
    Mode::Plain
}

/// Oracle: an anonymous PL/SQL block, or `CREATE [OR REPLACE] [EDITIONABLE]` of a
/// PL/SQL unit.
fn oracle_mode(words: &[String]) -> Mode {
    match words.first().map(String::as_str) {
        Some("declare" | "begin") => return Mode::Block,
        Some("create") => {}
        _ => return Mode::Plain,
    }
    for word in &words[1..] {
        match word.as_str() {
            "function" | "procedure" | "package" | "trigger" | "type" | "library" => {
                return Mode::Block;
            }
            "or" | "replace" | "editionable" | "noneditionable" => {}
            _ => return Mode::Plain,
        }
    }
    Mode::Plain
}

/// SQL Server: a batch with variables or control flow, or `CREATE | ALTER [OR ALTER]`
/// of a procedure, a function, or a trigger.
fn sql_server_mode(words: &[String]) -> Mode {
    match words.first().map(String::as_str) {
        Some("declare" | "if" | "while") => return Mode::Block,
        // `BEGIN TRANSACTION` is a statement. `BEGIN ... END` and `BEGIN TRY` are blocks.
        Some("begin") => {
            return match words.get(1).map(String::as_str) {
                None | Some("tran" | "transaction" | "distributed" | "dialog" | "conversation") => {
                    Mode::Plain
                }
                Some(_) => Mode::Block,
            };
        }
        Some("create" | "alter") => {}
        _ => return Mode::Plain,
    }
    for word in &words[1..] {
        match word.as_str() {
            "procedure" | "proc" | "function" | "trigger" => return Mode::Block,
            "or" | "alter" => {}
            _ => return Mode::Plain,
        }
    }
    Mode::Plain
}

impl Current {
    fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            content: None,
            paren_depth: 0,
            block_depth: 0,
            prefix: Vec::new(),
            mode: Mode::Plain,
            previous: Previous::Nothing,
        }
    }

    fn read_prefix(&mut self, word: &str) {
        if self.prefix.len() >= ROUTINE_PREFIX_WORDS || self.paren_depth > 0 {
            return;
        }
        self.prefix.push(word.to_owned());
        let mode = match self.dialect {
            Dialect::Standard => standard_mode(&self.prefix),
            Dialect::Mysql => mysql_mode(&self.prefix),
            Dialect::Oracle => oracle_mode(&self.prefix),
            Dialect::SqlServer => sql_server_mode(&self.prefix),
        };
        // A block or a routine stays one. `BEGIN` alone can become a block with its
        // second word.
        if self.mode == Mode::Plain || mode != Mode::Plain {
            self.mode = mode;
        }
    }

    /// Returns `true` if the previous token starts a statement in a MySQL routine body.
    fn is_statement_start(&self) -> bool {
        match &self.previous {
            Previous::Semicolon | Previous::Other(b':') => true,
            Previous::Word(word) => {
                ["begin", "then", "else", "do", "loop", "repeat"].contains(&word.as_str())
            }
            _ => false,
        }
    }

    fn read_word(&mut self, word: &str) {
        let word = word.to_ascii_lowercase();
        self.read_prefix(&word);
        if self.mode == Mode::Routine {
            let after_end = self.previous == Previous::Word("end".to_owned());
            match word.as_str() {
                // A body with `BEGIN ATOMIC ... END` contains semicolons.
                "begin" => self.block_depth += 1,
                // `CASE ... END` is in such a body. MySQL also has `END CASE`.
                "case" if after_end => {}
                "case" if self.block_depth > 0 => self.block_depth += 1,
                "end" => self.block_depth = self.block_depth.saturating_sub(1),
                // The compound statements of MySQL, for example `IF ... END IF`.
                "if" | "loop" | "repeat" | "while"
                    if self.dialect == Dialect::Mysql
                        && !after_end
                        && self.is_statement_start() =>
                {
                    self.block_depth += 1;
                }
                _ => {}
            }
        }
        self.previous = Previous::Word(word);
    }

    fn read(&mut self, sql: &str, token: &Token) {
        match token.kind {
            TokenKind::Comment | TokenKind::Separator => return,
            TokenKind::Semicolon => {
                self.previous = Previous::Semicolon;
                if self.mode != Mode::Block {
                    return;
                }
            }
            TokenKind::OpenParen => self.paren_depth += 1,
            TokenKind::CloseParen => self.paren_depth = self.paren_depth.saturating_sub(1),
            TokenKind::Word => self.read_word(&sql[token.start..token.end]),
            TokenKind::Quoted => self.previous = Previous::Other(b'\''),
            TokenKind::Other => self.previous = Previous::Other(sql.as_bytes()[token.start]),
        }
        let start = self.content.map_or(token.start, |(start, _)| start);
        self.content = Some((start, token.end));
    }

    fn can_end(&self) -> bool {
        self.paren_depth == 0 && self.block_depth == 0 && self.mode != Mode::Block
    }

    fn span(&self) -> Option<Span> {
        self.content.map(|(start, end)| Span { start, end })
    }
}

/// Reads a MySQL `DELIMITER` command that starts at `start`. Returns the new
/// delimiter (`None` for the semicolon) and the end of the line.
fn delimiter_command(sql: &str, start: usize) -> Option<(Option<String>, usize)> {
    const WORD: &str = "delimiter";
    let line_end = sql[start..]
        .find('\n')
        .map_or(sql.len(), |offset| start + offset);
    let line = &sql[start..line_end];
    if line.len() <= WORD.len() || !line[..WORD.len()].eq_ignore_ascii_case(WORD) {
        return None;
    }
    let rest = &line[WORD.len()..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let delimiter = rest.split_whitespace().next()?;
    let delimiter = (delimiter != ";").then(|| delimiter.to_owned());
    Some((delimiter, line_end))
}

/// Returns `true` if only white space is between the start of the line and `start`.
fn is_line_start(bytes: &[u8], start: usize) -> bool {
    bytes[..start]
        .iter()
        .rev()
        .take_while(|&&byte| byte != b'\n')
        .all(u8::is_ascii_whitespace)
}

/// Returns the statements of `sql` in sequence, in the standard dialect.
///
/// The splitter understands strings, quoted identifiers, dollar quotes, comments,
/// parentheses, and the `BEGIN ATOMIC` body of an SQL routine.
/// It ignores a statement that is empty or that contains only comments.
#[must_use]
pub fn split_statements(sql: &str) -> Vec<Span> {
    split_statements_in(sql, Dialect::Standard)
}

/// Returns the statements of `sql` in sequence, in `dialect`.
///
/// In addition to the rules of `split_statements`:
/// - MySQL: `DELIMITER` lines, and the `BEGIN ... END` body of a routine.
/// - Oracle: a PL/SQL block or unit ends at a line with only `/`, or at the end of the
///   text. The `/` line also ends a plain statement.
/// - SQL Server: a batch with `DECLARE`, `IF`, `WHILE`, or `BEGIN ... END`, and a
///   routine definition end at a `GO` line, or at the end of the text. The `GO` line
///   also ends a plain statement.
#[must_use]
pub fn split_statements_in(sql: &str, dialect: Dialect) -> Vec<Span> {
    let bytes = sql.as_bytes();
    let mut spans = Vec::new();
    let mut current = Current::new(dialect);
    let mut delimiter: Option<String> = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if dialect == Dialect::Mysql {
            if let Some(found) = delimiter.as_deref().filter(|d| sql[i..].starts_with(d)) {
                i += found.len();
                spans.extend(current.span());
                current = Current::new(dialect);
                continue;
            }
            if current.content.is_none()
                && is_line_start(bytes, i)
                && let Some((new, end)) = delimiter_command(sql, i)
            {
                delimiter = new;
                i = end;
                continue;
            }
        }
        let mut token = next_token(bytes, i, dialect);
        token.end = token.end.min(bytes.len());
        // A MySQL delimiter can follow a word without a space, for example `END$$`.
        if let Some(found) = delimiter.as_deref()
            && matches!(token.kind, TokenKind::Word | TokenKind::Other)
            && let Some(offset) = sql[token.start..token.end].find(found).filter(|o| *o > 0)
        {
            token.end = token.start + offset;
        }
        i = token.end;
        let ends = match token.kind {
            TokenKind::Separator => true,
            TokenKind::Semicolon => delimiter.is_none() && current.can_end(),
            _ => false,
        };
        if ends {
            spans.extend(current.span());
            current = Current::new(dialect);
        } else {
            current.read(sql, &token);
        }
    }
    spans.extend(current.span());
    spans
}

/// Returns the statement at the byte offset `offset` (the cursor position).
///
/// When the cursor is between two statements, the result is the statement before the cursor
/// on the same line, or else the next statement.
#[must_use]
pub fn statement_at(sql: &str, offset: usize) -> Option<Span> {
    span_at(sql, &split_statements(sql), offset)
}

/// Returns the span of `spans` at the byte offset `offset` of `text`, with the rules
/// of `statement_at`. `spans` are the statements of `text` in sequence.
#[must_use]
pub fn span_at(text: &str, spans: &[Span], offset: usize) -> Option<Span> {
    if let Some(span) = spans.iter().find(|s| s.start <= offset && offset <= s.end) {
        return Some(*span);
    }
    let before = spans.iter().rev().find(|s| s.end < offset);
    let after = spans.iter().find(|s| s.start > offset);
    let is_on_cursor_line =
        |span: &Span| !text.as_bytes()[span.end..offset.min(text.len())].contains(&b'\n');
    match (before, after) {
        (Some(before), _) if is_on_cursor_line(before) => Some(*before),
        (_, Some(after)) => Some(*after),
        (before, None) => before.copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statements(sql: &str) -> Vec<&str> {
        split_statements(sql)
            .into_iter()
            .map(|span| &sql[span.start..span.end])
            .collect()
    }

    #[test]
    fn splits_scripts() {
        let cases: &[(&str, &[&str])] = &[
            ("", &[]),
            ("  \n ", &[]),
            (";;;", &[]),
            ("select 1", &["select 1"]),
            ("select 1;", &["select 1"]),
            ("select 1; select 2", &["select 1", "select 2"]),
            ("  select 1 ;\n\n select 2 ;  ", &["select 1", "select 2"]),
            ("select ';'; select 2", &["select ';'", "select 2"]),
            (
                "select 'it''s;'; select 2",
                &["select 'it''s;'", "select 2"],
            ),
            (
                "select E'a\\';'; select 2",
                &["select E'a\\';'", "select 2"],
            ),
            ("select \"a;b\"; select 2", &["select \"a;b\"", "select 2"]),
            ("select $$a;b$$; select 2", &["select $$a;b$$", "select 2"]),
            (
                "select $x$ a; $$ ; $x$; select 2",
                &["select $x$ a; $$ ; $x$", "select 2"],
            ),
            ("select 1 -- a; b\n; select 2", &["select 1", "select 2"]),
            (
                "select /* a; /* b; */ c; */ 1; select 2",
                &["select /* a; /* b; */ c; */ 1", "select 2"],
            ),
            ("-- only a comment", &[]),
            ("select 1; -- end", &["select 1"]),
            ("/* start */ select 1", &["select 1"]),
            ("select 1 /* end */;", &["select 1"]),
            ("select $1; select $2", &["select $1", "select $2"]),
            ("select 'ü'; select 'ö'", &["select 'ü'", "select 'ö'"]),
            ("select (1; 2); select 3", &["select (1; 2)", "select 3"]),
            ("select 1); select 2", &["select 1)", "select 2"]),
            (
                "select 'not closed; select 2",
                &["select 'not closed; select 2"],
            ),
        ];
        for (sql, expected) in cases {
            assert_eq!(statements(sql), *expected, "{sql}");
        }
    }

    #[test]
    fn keeps_a_function_with_a_dollar_quoted_body() {
        let sql = "create function f() returns int as $$ begin return 1; end; $$ language plpgsql; select f()";

        assert_eq!(
            statements(sql),
            vec![
                "create function f() returns int as $$ begin return 1; end; $$ language plpgsql",
                "select f()"
            ]
        );
    }

    #[test]
    fn keeps_a_routine_with_an_atomic_body() {
        let function = "create or replace function f(a int) returns int begin atomic \
                        select 1; select case when a > 0 then 1 else 2 end; end";
        let procedure = "CREATE PROCEDURE p() BEGIN ATOMIC INSERT INTO t VALUES (1); END";
        let sql = format!("{function}; {procedure}; select 2");

        assert_eq!(statements(&sql), vec![function, procedure, "select 2"]);
    }

    #[test]
    fn begin_and_end_split_outside_a_routine() {
        assert_eq!(
            statements("begin; update t set a = 1; end; select 1"),
            vec!["begin", "update t set a = 1", "end", "select 1"]
        );
    }

    #[test]
    fn finds_the_statement_at_the_cursor() {
        let sql = "select 1;\n\nselect 2;\nselect 3";
        let at = |offset| statement_at(sql, offset).map(|span| &sql[span.start..span.end]);

        assert_eq!(at(0), Some("select 1"));
        assert_eq!(at(8), Some("select 1"));
        // After the semicolon, on the same line.
        assert_eq!(at(9), Some("select 1"));
        // On the empty line.
        assert_eq!(at(10), Some("select 2"));
        assert_eq!(at(15), Some("select 2"));
        assert_eq!(at(sql.len()), Some("select 3"));
    }

    fn statements_in(sql: &str, dialect: Dialect) -> Vec<&str> {
        split_statements_in(sql, dialect)
            .into_iter()
            .map(|span| &sql[span.start..span.end])
            .collect()
    }

    #[test]
    fn mysql_keeps_a_routine_with_compound_statements() {
        let procedure = "CREATE DEFINER=`root`@`%` PROCEDURE p(IN n INT)\nBEGIN\n  \
                         IF n > 0 THEN SELECT IF(n > 1, 'a', 'b'); ELSE SELECT 0; END IF;\n  \
                         lbl: LOOP LEAVE lbl; END LOOP;\n  \
                         CASE n WHEN 1 THEN SELECT 1; END CASE;\n  \
                         WHILE n > 0 DO SET n = n - 1; END WHILE;\nEND";
        let sql = format!("{procedure};\nSELECT `a;b` FROM t # c;\n;");

        assert_eq!(
            statements_in(&sql, Dialect::Mysql),
            vec![procedure, "SELECT `a;b` FROM t"]
        );
    }

    #[test]
    fn mysql_reads_delimiter_lines() {
        let sql = "DELIMITER $$\nCREATE TRIGGER t BEFORE INSERT ON a FOR EACH ROW BEGIN SET @x = 1; END$$\n\
                   SELECT 1$$\ndelimiter ;\nSELECT 2; SELECT 3";

        assert_eq!(
            statements_in(sql, Dialect::Mysql),
            vec![
                "CREATE TRIGGER t BEFORE INSERT ON a FOR EACH ROW BEGIN SET @x = 1; END",
                "SELECT 1",
                "SELECT 2",
                "SELECT 3"
            ]
        );
        assert_eq!(
            statements_in(
                "DELIMITER //\nCREATE FUNCTION f() RETURNS INT RETURN 1;//",
                Dialect::Mysql
            ),
            vec!["CREATE FUNCTION f() RETURNS INT RETURN 1"]
        );
    }

    #[test]
    fn oracle_keeps_plsql_blocks_to_the_slash_line() {
        let block = "DECLARE\n  n NUMBER := 1;\nBEGIN\n  UPDATE t SET a = n;\nEND;";
        let unit = "create or replace package body p as\n  procedure x is begin null; end;\nend p;";
        let sql = format!(
            "select 1 from dual;\n{block}\n/\n{unit}\n/\nselect q'[a;]' from dual\n/\nBEGIN NULL; END;"
        );

        assert_eq!(
            statements_in(&sql, Dialect::Oracle),
            vec![
                "select 1 from dual",
                block,
                unit,
                "select q'[a;]' from dual",
                "BEGIN NULL; END;"
            ]
        );
    }

    #[test]
    fn sql_server_keeps_batches_to_the_go_line() {
        let batch = "DECLARE @n int = 1;\nIF @n > 0\nBEGIN\n  SELECT [a;b] FROM t;\nEND";
        let procedure =
            "CREATE OR ALTER PROCEDURE dbo.p AS\nBEGIN\n  SET NOCOUNT ON;\n  SELECT 1;\nEND;";
        let sql = format!(
            "BEGIN TRAN; UPDATE t SET a = 1 WHERE b = 2; COMMIT;\n{batch}\nGO\n{procedure}\ngo\nselect 1\nGO\nselect 2"
        );

        assert_eq!(
            statements_in(&sql, Dialect::SqlServer),
            vec![
                "BEGIN TRAN",
                "UPDATE t SET a = 1 WHERE b = 2",
                "COMMIT",
                batch,
                procedure,
                "select 1",
                "select 2"
            ]
        );
    }

    #[test]
    fn the_cursor_after_the_last_statement_selects_it() {
        assert_eq!(
            statement_at("select 1;\n\n", 11),
            Some(Span { start: 0, end: 8 })
        );
        assert_eq!(statement_at("  ", 1), None);
    }
}

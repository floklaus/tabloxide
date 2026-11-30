//! Classification of statements.

use super::Dialect;
use super::lexer::{Token, TokenKind, tokenize_in};
use serde::Serialize;

const DATA_CHANGE_WORDS: [&str; 4] = ["insert", "update", "delete", "merge"];

/// First keywords of statements that only read data.
const READ_WORDS: [&str; 8] = [
    "select",
    "table",
    "values",
    "from",
    "describe",
    "summarize",
    "pivot",
    "unpivot",
];

/// Returns `true` if the backend can read the result of `statement` in pages
/// and cancel the statement to close the result early.
///
/// This is correct only for a statement that reads data. A cancel of a statement
/// that changes data undoes the change. Thus the function accepts `SELECT`, `TABLE`,
/// `VALUES`, and `WITH` that has no data change in it. It also accepts the read
/// statements of DuckDB: `FROM`, `DESCRIBE`, `SUMMARIZE`, `PIVOT`, and `UNPIVOT`.
#[must_use]
pub fn is_pageable(statement: &str) -> bool {
    is_pageable_in(statement, Dialect::Standard)
}

/// `is_pageable` for a statement of `dialect`. MySQL also accepts `SHOW`, `DESCRIBE`,
/// and `DESC`.
#[must_use]
pub fn is_pageable_in(statement: &str, dialect: Dialect) -> bool {
    let tokens = tokenize_in(statement, dialect);
    let mut words = tokens.iter().filter(|t| t.kind == TokenKind::Word);
    let Some(first) = words.next() else {
        return false;
    };
    let is = |token: &Token, word: &str| token.is_word(statement, word);
    if READ_WORDS.iter().any(|w| is(first, w)) {
        return true;
    }
    if dialect == Dialect::Mysql && ["show", "desc"].iter().any(|w| is(first, w)) {
        return true;
    }
    is(first, "with") && !words.any(|token| DATA_CHANGE_WORDS.iter().any(|w| is(token, w)))
}

/// Returns the first keyword of `statement` in lower case. Comments before it do not count.
/// Returns `None` if the statement does not start with a word, for example if it
/// starts with a parenthesis.
#[must_use]
pub fn first_keyword(statement: &str) -> Option<String> {
    first_keyword_in(statement, Dialect::Standard)
}

/// `first_keyword` for a statement of `dialect`.
#[must_use]
pub fn first_keyword_in(statement: &str, dialect: Dialect) -> Option<String> {
    let tokens = tokenize_in(statement, dialect);
    let first = tokens.iter().find(|t| t.kind != TokenKind::Comment)?;
    (first.kind == TokenKind::Word).then(|| statement[first.start..first.end].to_ascii_lowercase())
}

/// Returns `true` if `statement` has the word `word` outside of comments, strings,
/// and quoted identifiers. The comparison ignores ASCII case.
#[must_use]
pub fn has_word(statement: &str, word: &str) -> bool {
    has_word_in(statement, word, Dialect::Standard)
}

/// `has_word` for a statement of `dialect`.
#[must_use]
pub fn has_word_in(statement: &str, word: &str, dialect: Dialect) -> bool {
    tokenize_in(statement, dialect)
        .iter()
        .any(|token| token.is_word(statement, word))
}

/// Why a statement needs a confirmation before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    Drop,
    Truncate,
    Alter,
    /// `DELETE` without `WHERE` removes all rows.
    DeleteWithoutWhere,
    /// `UPDATE` without `WHERE` changes all rows.
    UpdateWithoutWhere,
    /// `COPY ... TO` and `EXPORT DATABASE` write files on a disk.
    WriteFile,
    /// `INSTALL` and `LOAD` add program code to the database engine.
    LoadExtension,
    /// `LOAD CSV` of Cypher reads a file or a URL from the database server.
    LoadFile,
    /// A MongoDB `$out` or `$merge` stage replaces or changes the documents of a collection.
    Overwrite,
    /// The application does not know the statement, so it cannot check it.
    Unchecked,
}

/// The keywords of `statement` that are not in parentheses, in lower case.
fn top_level_words(statement: &str, dialect: Dialect) -> Vec<String> {
    let mut depth = 0_usize;
    let mut words = Vec::new();
    for token in tokenize_in(statement, dialect) {
        match token.kind {
            TokenKind::OpenParen => depth += 1,
            TokenKind::CloseParen => depth = depth.saturating_sub(1),
            TokenKind::Word if depth == 0 => {
                words.push(statement[token.start..token.end].to_ascii_lowercase());
            }
            _ => {}
        }
    }
    words
}

/// Each keyword of `statement`, also in parentheses, in lower case.
fn top_level_words_with_parens(statement: &str, dialect: Dialect) -> Vec<String> {
    tokenize_in(statement, dialect)
        .into_iter()
        .filter(|token| token.kind == TokenKind::Word)
        .map(|token| statement[token.start..token.end].to_ascii_lowercase())
        .collect()
}

/// Returns the risk of a destructive statement, or `None` for a different statement.
///
/// The function reads keywords only. It does not find a destructive statement in the
/// body of a function or in dynamic SQL.
#[must_use]
pub fn classify_risk(statement: &str) -> Option<Risk> {
    classify_risk_in(statement, Dialect::Standard)
}

/// The verbs that make a PL/SQL block or a T-SQL batch destructive.
const BLOCK_RISK_WORDS: [&str; 5] = ["drop", "truncate", "alter", "delete", "update"];

/// Returns `true` if `first` starts a PL/SQL block or a T-SQL batch with control flow.
fn starts_block(dialect: Dialect, first: &str, second: Option<&str>) -> bool {
    match dialect {
        Dialect::Oracle => first == "declare" || first == "begin",
        Dialect::SqlServer => match first {
            "declare" | "if" | "while" => true,
            "begin" => !matches!(
                second,
                None | Some("tran" | "transaction" | "distributed" | "dialog" | "conversation")
            ),
            _ => false,
        },
        Dialect::Standard | Dialect::Mysql => false,
    }
}

/// `classify_risk` for a statement of `dialect`.
///
/// - A PL/SQL block or a T-SQL batch has several statements. If one of its words is
///   a destructive verb, its risk is `Unchecked`.
/// - In MySQL, `LOAD DATA` reads a file, and `SELECT ... INTO OUTFILE` writes one.
#[must_use]
pub fn classify_risk_in(statement: &str, dialect: Dialect) -> Option<Risk> {
    let words = top_level_words(statement, dialect);
    let first = words.first()?;
    if starts_block(dialect, first, words.get(1).map(String::as_str)) {
        let all = top_level_words_with_parens(statement, dialect);
        return all
            .iter()
            .any(|word| BLOCK_RISK_WORDS.contains(&word.as_str()))
            .then_some(Risk::Unchecked);
    }
    if dialect == Dialect::Mysql {
        if first == "load" {
            return Some(Risk::LoadFile);
        }
        if first == "select"
            && words
                .iter()
                .any(|word| word == "outfile" || word == "dumpfile")
        {
            return Some(Risk::WriteFile);
        }
    }
    let has_where = words.iter().any(|word| word == "where");
    // The primary verb of `WITH ... DELETE` is after the common table expressions.
    let verbs = [
        "drop", "truncate", "alter", "delete", "update", "insert", "select", "copy", "export",
        "install", "load",
    ];
    let has = |word: &str| words.iter().any(|candidate| candidate == word);
    let verb = words.iter().find(|word| verbs.contains(&word.as_str()))?;
    let first = words.first()?;
    if first != verb && first != "with" {
        return None;
    }
    match verb.as_str() {
        "drop" => Some(Risk::Drop),
        "truncate" => Some(Risk::Truncate),
        "alter" => Some(Risk::Alter),
        "delete" if !has_where => Some(Risk::DeleteWithoutWhere),
        "update" if !has_where => Some(Risk::UpdateWithoutWhere),
        // `COPY ... TO STDOUT` sends the data to the client and writes no file.
        "copy" if has("to") && !has("stdout") => Some(Risk::WriteFile),
        "export" => Some(Risk::WriteFile),
        "install" | "load" => Some(Risk::LoadExtension),
        _ => None,
    }
}

/// Returns `true` if `statement` can contain a password.
///
/// The query history does not record the text of such a statement. The function finds
/// the keyword `PASSWORD` (for example in `ALTER ROLE`) and a connection string in a
/// string literal (for example in `dblink`).
#[must_use]
pub fn can_contain_password(statement: &str) -> bool {
    can_contain_password_in(statement, Dialect::Standard)
}

/// `can_contain_password` for a statement of `dialect`. MySQL also has `IDENTIFIED BY`,
/// and Oracle has `IDENTIFIED BY` for users and database links.
#[must_use]
pub fn can_contain_password_in(statement: &str, dialect: Dialect) -> bool {
    let tokens = tokenize_in(statement, dialect);
    let identified = dialect != Dialect::Standard
        && tokens
            .iter()
            .any(|token| token.is_word(statement, "identified"));
    identified
        || tokens.iter().any(|token| match token.kind {
            TokenKind::Word => token.is_word(statement, "password"),
            TokenKind::Quoted => statement[token.start..token.end]
                .to_ascii_lowercase()
                .contains("password"),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_keyword_ignores_comments_and_needs_a_word() {
        assert_eq!(
            first_keyword("-- c\n/* d */ Select 1").as_deref(),
            Some("select")
        );
        assert_eq!(first_keyword("(analyze) delete from t"), None);
        assert_eq!(first_keyword("  "), None);
    }

    #[test]
    fn has_word_ignores_strings_and_comments() {
        assert!(has_word("select * INTO copy from t", "into"));
        assert!(!has_word("select 'into' from t -- into", "into"));
        assert!(!has_word("select intox from t", "into"));
    }

    #[test]
    fn classifies_statements() {
        let cases = [
            ("select * from t", true),
            ("  -- comment\n SELECT 1", true),
            ("(select 1) union (select 2)", true),
            ("table t", true),
            ("values (1), (2)", true),
            ("with a as (select 1) select * from a", true),
            ("with a as (select 'delete') select * from a", true),
            (
                "with a as (delete from t returning *) select * from a",
                false,
            ),
            (
                "WITH a AS (SELECT 1) INSERT INTO t SELECT * FROM a RETURNING *",
                false,
            ),
            ("delete from t returning *", false),
            ("update t set a = 1 returning *", false),
            ("insert into t values (1) returning *", false),
            ("explain analyze delete from t", false),
            ("show all", false),
            ("from t select a", true),
            ("FROM 'data.csv'", true),
            ("describe t", true),
            ("summarize select * from t", true),
            ("pivot t on a using sum(b)", true),
            ("copy t to 'out.csv'", false),
            ("", false),
            ("-- comment", false),
        ];
        for (statement, expected) in cases {
            assert_eq!(is_pageable(statement), expected, "{statement}");
        }
    }

    #[test]
    fn classifies_destructive_statements() {
        let cases = [
            ("DROP TABLE item", Some(Risk::Drop)),
            ("  -- cleanup\n drop schema s cascade", Some(Risk::Drop)),
            ("truncate item", Some(Risk::Truncate)),
            ("ALTER TABLE item DROP COLUMN a", Some(Risk::Alter)),
            ("delete from item", Some(Risk::DeleteWithoutWhere)),
            ("DELETE FROM item WHERE id = 1", None),
            ("update item set a = 1", Some(Risk::UpdateWithoutWhere)),
            ("update item set a = 1 where id = 2", None),
            // A `WHERE` in a subquery does not limit the rows of the statement.
            (
                "update item set a = (select b from t where c = 1)",
                Some(Risk::UpdateWithoutWhere),
            ),
            (
                "with old as (select id from t where a) delete from item",
                Some(Risk::DeleteWithoutWhere),
            ),
            ("with old as (select 1) delete from item where id = 1", None),
            ("select 'drop table item'", None),
            ("select * from item", None),
            ("insert into item values (1)", None),
            ("create table item (a int)", None),
            ("explain delete from item", None),
            ("COPY item TO 'out.csv'", Some(Risk::WriteFile)),
            (
                "copy (select * from item where a) to '/tmp/x.parquet' (format parquet)",
                Some(Risk::WriteFile),
            ),
            ("copy item to stdout", None),
            ("copy item from 'in.csv'", None),
            ("EXPORT DATABASE 'backup'", Some(Risk::WriteFile)),
            ("install httpfs", Some(Risk::LoadExtension)),
            ("LOAD 'my_extension'", Some(Risk::LoadExtension)),
            ("select load from item", None),
            ("", None),
        ];
        for (statement, expected) in cases {
            assert_eq!(classify_risk(statement), expected, "{statement}");
        }
    }

    #[test]
    fn finds_statements_that_can_contain_a_password() {
        let cases = [
            ("ALTER ROLE app PASSWORD 'secret'", true),
            ("create user u with password 'x'", true),
            (
                "SELECT * FROM dblink('host=a password=b', 'select 1') AS t(a int)",
                true,
            ),
            (
                "CREATE USER MAPPING FOR u SERVER s OPTIONS (user 'a', password 'b')",
                true,
            ),
            ("SELECT password_hash FROM account", false),
            ("SELECT 1 -- password", false),
            ("SELECT * FROM item", false),
        ];
        for (statement, expected) in cases {
            assert_eq!(can_contain_password(statement), expected, "{statement}");
        }
    }

    #[test]
    fn blocks_with_a_destructive_verb_are_unchecked() {
        let oracle = Dialect::Oracle;
        assert_eq!(
            classify_risk_in("BEGIN DELETE FROM t WHERE a = 1; END;", oracle),
            Some(Risk::Unchecked)
        );
        assert_eq!(
            classify_risk_in("BEGIN dbms_output.put_line('x'); END;", oracle),
            None
        );
        assert_eq!(classify_risk_in("DROP TABLE t", oracle), Some(Risk::Drop));

        let server = Dialect::SqlServer;
        assert_eq!(
            classify_risk_in("IF OBJECT_ID('t') IS NOT NULL DROP TABLE [t]", server),
            Some(Risk::Unchecked)
        );
        assert_eq!(classify_risk_in("BEGIN TRAN", server), None);
        assert_eq!(
            classify_risk_in("DELETE FROM [t]", server),
            Some(Risk::DeleteWithoutWhere)
        );
    }

    #[test]
    fn mysql_files_and_passwords() {
        let mysql = Dialect::Mysql;
        assert_eq!(
            classify_risk_in("LOAD DATA INFILE 'a.csv' INTO TABLE t", mysql),
            Some(Risk::LoadFile)
        );
        assert_eq!(
            classify_risk_in("SELECT * FROM t INTO OUTFILE '/tmp/a'", mysql),
            Some(Risk::WriteFile)
        );
        assert!(can_contain_password_in(
            "CREATE USER u IDENTIFIED BY 'x'",
            mysql
        ));
        assert!(!can_contain_password("CREATE USER u IDENTIFIED BY 'x'"));
        assert!(is_pageable_in("SHOW TABLES", mysql));
        assert!(!is_pageable("SHOW TABLES"));
    }
}

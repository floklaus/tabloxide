//! A small SQL lexer. It finds the token borders that the splitter and the classifier need.
//! It does not check the syntax. Each dialect has its own quotes and comments.

use super::Dialect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A keyword or an identifier without quotes.
    Word,
    Semicolon,
    OpenParen,
    CloseParen,
    /// A line comment or a block comment.
    Comment,
    /// A string, a quoted identifier, or a dollar-quoted string.
    Quoted,
    /// A number, an operator, or a different character.
    Other,
    /// A line that ends a statement and is not part of it: `/` in Oracle and `GO`
    /// in SQL Server.
    Separator,
}

/// One token. `start` and `end` are byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

impl Token {
    /// Returns `true` if the token is the word `word`. The comparison ignores ASCII case.
    pub(crate) fn is_word(&self, sql: &str, word: &str) -> bool {
        self.kind == TokenKind::Word && sql[self.start..self.end].eq_ignore_ascii_case(word)
    }
}

fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn is_word_part(byte: u8) -> bool {
    is_word_start(byte) || byte.is_ascii_digit() || byte == b'$'
}

/// Returns the offset after a quoted section that starts at `start`.
/// A doubled quote is an escaped quote. With `backslash`, a backslash escapes the next byte.
/// A section without an end continues to the end of the text.
fn quoted_end(bytes: &[u8], start: usize, quote: u8, backslash: bool) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if backslash && bytes[i] == b'\\' {
            i += 2;
        } else if bytes[i] != quote {
            i += 1;
        } else if bytes.get(i + 1) == Some(&quote) {
            i += 2;
        } else {
            return i + 1;
        }
    }
    bytes.len()
}

fn line_comment_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |offset| start + offset)
}

/// PostgreSQL and SQL Server block comments can contain block comments. With
/// `nested` false, the first `*/` ends the comment.
fn block_comment_end(bytes: &[u8], start: usize, nested: bool) -> usize {
    let mut depth = 0_usize;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"/*") && (nested || depth == 0) {
            depth += 1;
            i += 2;
        } else if bytes[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// Returns the offset after the opening tag (`$$` or `$tag$`) that starts at `start`.
fn dollar_tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'$' {
            return Some(i + 1);
        }
        let is_first = i == start + 1;
        let is_tag_byte = is_word_start(byte) || (!is_first && byte.is_ascii_digit());
        if !is_tag_byte {
            return None;
        }
        i += 1;
    }
    None
}

/// Returns the offset after a dollar-quoted string that starts at `start`,
/// or `None` if the `$` does not start a dollar quote.
fn dollar_quote_end(bytes: &[u8], start: usize) -> Option<usize> {
    let body_start = dollar_tag_end(bytes, start)?;
    let tag = &bytes[start..body_start];
    let end = bytes[body_start..]
        .windows(tag.len())
        .position(|window| window == tag)
        .map_or(bytes.len(), |offset| body_start + offset + tag.len());
    Some(end)
}

fn word_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| !is_word_part(b))
        .map_or(bytes.len(), |offset| start + offset)
}

fn number_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| !(is_word_part(b) || b == b'.'))
        .map_or(bytes.len(), |offset| start + offset)
}

/// A string can have a one-letter prefix. In the standard dialect, only the prefix
/// `E` enables backslash escapes. In MySQL, each string has backslash escapes.
fn prefixed_string_end(bytes: &[u8], start: usize, end: usize, dialect: Dialect) -> Option<usize> {
    if end - start != 1 || bytes.get(end) != Some(&b'\'') {
        return None;
    }
    let backslash = dialect == Dialect::Mysql;
    match bytes[start].to_ascii_lowercase() {
        b'e' if dialect == Dialect::Standard => Some(quoted_end(bytes, end, b'\'', true)),
        b'b' | b'x' | b'n' => Some(quoted_end(bytes, end, b'\'', backslash)),
        _ => None,
    }
}

/// The closing delimiter of an Oracle quote such as `q'[text]'`.
fn closing_delimiter(open: u8) -> u8 {
    match open {
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        b'(' => b')',
        other => other,
    }
}

/// Returns the offset after an Oracle quote `q'Xtext X'` or `nq'Xtext X'` that starts
/// at `start`, or `None` if the word at `start..end` does not start such a quote.
fn oracle_quote_end(bytes: &[u8], start: usize, end: usize) -> Option<usize> {
    let word = bytes[start..end].to_ascii_lowercase();
    if !(word == b"q" || word == b"nq") || bytes.get(end) != Some(&b'\'') {
        return None;
    }
    let open = *bytes.get(end + 1)?;
    let close = closing_delimiter(open);
    let body = end + 2;
    let found = bytes
        .get(body..)?
        .windows(2)
        .position(|pair| pair == [close, b'\''])
        .map_or(bytes.len(), |offset| body + offset + 2);
    Some(found)
}

/// Returns `true` if the bytes from `start` to the end of the line are white space,
/// or a line comment after white space.
fn rest_of_line_is_empty(bytes: &[u8], start: usize) -> bool {
    let end = line_comment_end(bytes, start);
    let rest = &bytes[start..end];
    let text = rest.trim_ascii_start();
    text.is_empty() || text.starts_with(b"--")
}

/// Returns `true` if only white space is between the start of the line and `start`.
fn is_line_start(bytes: &[u8], start: usize) -> bool {
    bytes[..start]
        .iter()
        .rev()
        .take_while(|&&byte| byte != b'\n')
        .all(u8::is_ascii_whitespace)
}

/// Returns the end of a separator line that starts at `start`, or `None`.
fn separator_end(bytes: &[u8], start: usize, dialect: Dialect) -> Option<usize> {
    match dialect {
        Dialect::Oracle if bytes[start] == b'/' => (is_line_start(bytes, start)
            && rest_of_line_is_empty(bytes, start + 1))
        .then_some(start + 1),
        Dialect::SqlServer if bytes[start].eq_ignore_ascii_case(&b'g') => {
            let end = word_end(bytes, start);
            if !bytes[start..end].eq_ignore_ascii_case(b"go") || !is_line_start(bytes, start) {
                return None;
            }
            // `GO 5` repeats the batch. The count is part of the separator.
            let after_space = end + bytes[end..].iter().take_while(|b| **b == b' ').count();
            let count_end = after_space
                + bytes[after_space..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
            let end = if count_end > after_space {
                count_end
            } else {
                end
            };
            rest_of_line_is_empty(bytes, end).then_some(end)
        }
        _ => None,
    }
}

fn word_token(bytes: &[u8], start: usize, dialect: Dialect) -> Token {
    let end = word_end(bytes, start);
    let quoted = match dialect {
        Dialect::Oracle => oracle_quote_end(bytes, start, end)
            .or_else(|| prefixed_string_end(bytes, start, end, dialect)),
        _ => prefixed_string_end(bytes, start, end, dialect),
    };
    match quoted {
        Some(string_end) => Token {
            kind: TokenKind::Quoted,
            start,
            end: string_end,
        },
        None => Token {
            kind: TokenKind::Word,
            start,
            end,
        },
    }
}

/// Returns the token that starts at `start`. `bytes[start]` is not white space.
pub(crate) fn next_token(bytes: &[u8], start: usize, dialect: Dialect) -> Token {
    let token = |kind, end| Token { kind, start, end };
    let rest = &bytes[start..];
    if let Some(end) = separator_end(bytes, start, dialect) {
        return token(TokenKind::Separator, end);
    }
    let is_mysql = dialect == Dialect::Mysql;
    match bytes[start] {
        b';' => token(TokenKind::Semicolon, start + 1),
        b'(' => token(TokenKind::OpenParen, start + 1),
        b')' => token(TokenKind::CloseParen, start + 1),
        b'\'' => token(TokenKind::Quoted, quoted_end(bytes, start, b'\'', is_mysql)),
        b'"' => token(TokenKind::Quoted, quoted_end(bytes, start, b'"', is_mysql)),
        b'`' if is_mysql => token(TokenKind::Quoted, quoted_end(bytes, start, b'`', false)),
        b'[' if dialect == Dialect::SqlServer => {
            token(TokenKind::Quoted, quoted_end(bytes, start, b']', false))
        }
        b'#' if is_mysql => token(TokenKind::Comment, line_comment_end(bytes, start)),
        // In MySQL, `--` starts a comment only before white space.
        b'-' if rest.starts_with(b"--")
            && (!is_mysql || rest.get(2).is_none_or(u8::is_ascii_whitespace)) =>
        {
            token(TokenKind::Comment, line_comment_end(bytes, start))
        }
        b'/' if rest.starts_with(b"/*") => {
            let nested = matches!(dialect, Dialect::Standard | Dialect::SqlServer);
            token(TokenKind::Comment, block_comment_end(bytes, start, nested))
        }
        b'$' if dialect == Dialect::Standard => match dollar_quote_end(bytes, start) {
            Some(end) => token(TokenKind::Quoted, end),
            // A parameter such as `$1`.
            None => token(TokenKind::Other, number_end(bytes, start + 1)),
        },
        byte if is_word_start(byte) => word_token(bytes, start, dialect),
        byte if byte.is_ascii_digit() => token(TokenKind::Other, number_end(bytes, start)),
        _ => token(TokenKind::Other, start + 1),
    }
}

/// Splits `sql` into tokens of the standard dialect. The result does not contain
/// whitespace.
#[cfg(test)]
pub(crate) fn tokenize(sql: &str) -> Vec<Token> {
    tokenize_in(sql, Dialect::Standard)
}

/// Splits `sql` into tokens of `dialect`. The result does not contain whitespace.
pub(crate) fn tokenize_in(sql: &str, dialect: Dialect) -> Vec<Token> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let token = next_token(bytes, i, dialect);
        // An escape at the end of the text can put the end after the last byte.
        let end = token.end.min(bytes.len());
        tokens.push(Token { end, ..token });
        i = end;
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(sql: &str) -> Vec<(TokenKind, &str)> {
        tokenize(sql)
            .into_iter()
            .map(|t| (t.kind, &sql[t.start..t.end]))
            .collect()
    }

    #[test]
    fn finds_words_and_punctuation() {
        assert_eq!(
            kinds("select (a1);"),
            vec![
                (TokenKind::Word, "select"),
                (TokenKind::OpenParen, "("),
                (TokenKind::Word, "a1"),
                (TokenKind::CloseParen, ")"),
                (TokenKind::Semicolon, ";"),
            ]
        );
    }

    #[test]
    fn one_quoted_token_for_each_string_form() {
        let cases = [
            "'a;b'",
            "'it''s;'",
            "E'a\\';b'",
            "e'\\\\'",
            "\"a;\"\"b\"",
            "$$a;b$$",
            "$fn$ a; $$ b; $fn$",
            "$_t1$;$_t1$",
            "N'a;'",
            "'not closed; select 1",
            "$$not closed; select 1",
        ];
        for case in cases {
            assert_eq!(kinds(case), vec![(TokenKind::Quoted, case)], "{case}");
        }
    }

    #[test]
    fn backslash_is_not_an_escape_in_a_standard_string() {
        assert_eq!(
            kinds("'a\\';"),
            vec![(TokenKind::Quoted, "'a\\'"), (TokenKind::Semicolon, ";")]
        );
    }

    #[test]
    fn comments_end_correctly() {
        assert_eq!(
            kinds("-- a;\nx /* b; /* c; */ d; */ y"),
            vec![
                (TokenKind::Comment, "-- a;"),
                (TokenKind::Word, "x"),
                (TokenKind::Comment, "/* b; /* c; */ d; */"),
                (TokenKind::Word, "y"),
            ]
        );
    }

    #[test]
    fn a_parameter_is_not_a_dollar_quote() {
        assert_eq!(
            kinds("$1;$2"),
            vec![
                (TokenKind::Other, "$1"),
                (TokenKind::Semicolon, ";"),
                (TokenKind::Other, "$2"),
            ]
        );
    }

    #[test]
    fn a_dollar_in_an_identifier_is_not_a_dollar_quote() {
        assert_eq!(
            kinds("a$b$;"),
            vec![(TokenKind::Word, "a$b$"), (TokenKind::Semicolon, ";")]
        );
    }

    #[test]
    fn text_that_is_not_ascii_does_not_break_the_borders() {
        assert_eq!(
            kinds("sélect 'ü;' ;"),
            vec![
                (TokenKind::Word, "sélect"),
                (TokenKind::Quoted, "'ü;'"),
                (TokenKind::Semicolon, ";"),
            ]
        );
    }

    #[test]
    fn an_escape_at_the_end_stays_in_the_text() {
        assert_eq!(kinds("E'a\\"), vec![(TokenKind::Quoted, "E'a\\")]);
    }

    fn kinds_in(sql: &str, dialect: Dialect) -> Vec<(TokenKind, &str)> {
        tokenize_in(sql, dialect)
            .into_iter()
            .map(|t| (t.kind, &sql[t.start..t.end]))
            .collect()
    }

    #[test]
    fn mysql_has_backticks_hash_comments_and_backslash_escapes() {
        let mysql = Dialect::Mysql;
        for case in ["`a;``b`", "'it\\'s;'", "\"a\\\";\"", "x'0A'", "N'a\\';'"] {
            assert_eq!(
                kinds_in(case, mysql),
                vec![(TokenKind::Quoted, case)],
                "{case}"
            );
        }
        assert_eq!(
            kinds_in("a # b;\nc --d\n-- e;\nf", mysql),
            vec![
                (TokenKind::Word, "a"),
                (TokenKind::Comment, "# b;"),
                (TokenKind::Word, "c"),
                (TokenKind::Other, "-"),
                (TokenKind::Other, "-"),
                (TokenKind::Word, "d"),
                (TokenKind::Comment, "-- e;"),
                (TokenKind::Word, "f"),
            ]
        );
        assert_eq!(
            kinds_in("$$;", mysql),
            vec![
                (TokenKind::Other, "$"),
                (TokenKind::Other, "$"),
                (TokenKind::Semicolon, ";"),
            ]
        );
    }

    #[test]
    fn sql_server_has_brackets_and_go_lines() {
        let server = Dialect::SqlServer;
        assert_eq!(
            kinds_in("[a;]]b] N'c;'", server),
            vec![(TokenKind::Quoted, "[a;]]b]"), (TokenKind::Quoted, "N'c;'")]
        );
        assert_eq!(
            kinds_in("select 1\n  go\nselect go\nGO 3 -- again\ngo;", server),
            vec![
                (TokenKind::Word, "select"),
                (TokenKind::Other, "1"),
                (TokenKind::Separator, "go"),
                (TokenKind::Word, "select"),
                (TokenKind::Word, "go"),
                (TokenKind::Separator, "GO 3"),
                (TokenKind::Comment, "-- again"),
                (TokenKind::Word, "go"),
                (TokenKind::Semicolon, ";"),
            ]
        );
    }

    #[test]
    fn oracle_has_q_quotes_and_slash_lines() {
        let oracle = Dialect::Oracle;
        for case in ["q'[it's; ]'", "Q'{a}'", "nq'!x;!'", "q'<a>'", "q'(b)'"] {
            assert_eq!(
                kinds_in(case, oracle),
                vec![(TokenKind::Quoted, case)],
                "{case}"
            );
        }
        assert_eq!(
            kinds_in("end;\n/\nselect 4 / 2 from dual\n /  \n", oracle),
            vec![
                (TokenKind::Word, "end"),
                (TokenKind::Semicolon, ";"),
                (TokenKind::Separator, "/"),
                (TokenKind::Word, "select"),
                (TokenKind::Other, "4"),
                (TokenKind::Other, "/"),
                (TokenKind::Other, "2"),
                (TokenKind::Word, "from"),
                (TokenKind::Word, "dual"),
                (TokenKind::Separator, "/"),
            ]
        );
        assert_eq!(
            kinds_in("/* a /* b */ c", oracle),
            vec![(TokenKind::Comment, "/* a /* b */"), (TokenKind::Word, "c")]
        );
    }

    #[test]
    fn the_standard_dialect_has_no_separator_lines() {
        assert_eq!(
            kinds("go\n/"),
            vec![(TokenKind::Word, "go"), (TokenKind::Other, "/")]
        );
    }
}

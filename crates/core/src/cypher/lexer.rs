//! A small Cypher lexer. It finds the token borders that the splitter and the
//! classifier need. It does not check the syntax.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// A keyword, a variable, a label, or a different name without quotes.
    Word,
    Semicolon,
    OpenParen,
    CloseParen,
    OpenBrace,
    CloseBrace,
    OpenBracket,
    CloseBracket,
    Colon,
    Dot,
    /// A line comment or a block comment.
    Comment,
    /// A string, or a name in backticks.
    Quoted,
    /// A parameter such as `$name`.
    Parameter,
    /// A number, an operator, or a different character.
    Other,
}

/// One token. `start` and `end` are byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `true` for a letter of a name. A character that is not ASCII is a letter, except
/// white space such as the no-break space: Neo4j reads it as a space, thus it must
/// end a word, for example in `DETACH\u{a0}DELETE`.
fn is_word_char(c: char) -> bool {
    if c.is_ascii() {
        is_word_byte(c as u8)
    } else {
        !c.is_whitespace()
    }
}

/// The offset after the name that starts at `start`.
fn word_end(text: &str, start: usize) -> usize {
    text[start..]
        .char_indices()
        .find(|(_, c)| !is_word_char(*c))
        .map_or(text.len(), |(offset, _)| start + offset)
}

/// Returns the offset after a quoted section that starts at `start`. In a string, a
/// backslash escapes the next byte. In a name in backticks, two backticks are one
/// backtick. A section without an end continues to the end of the text.
fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let is_name = quote == b'`';
    let mut i = start + 1;
    while i < bytes.len() {
        if !is_name && bytes[i] == b'\\' {
            i += 2;
        } else if bytes[i] != quote {
            i += 1;
        } else if is_name && bytes.get(i + 1) == Some(&quote) {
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

/// A block comment of Cypher cannot contain a block comment.
fn block_comment_end(bytes: &[u8], start: usize) -> usize {
    bytes[start + 2..]
        .windows(2)
        .position(|window| window == b"*/")
        .map_or(bytes.len(), |offset| start + 2 + offset + 2)
}

fn run_end(bytes: &[u8], start: usize, is_part: fn(u8) -> bool) -> usize {
    bytes[start..]
        .iter()
        .position(|&b| !is_part(b))
        .map_or(bytes.len(), |offset| start + offset)
}

fn next_token(text: &str, start: usize) -> Token {
    let bytes = text.as_bytes();
    let token = |kind, end| Token { kind, start, end };
    let rest = &bytes[start..];
    match bytes[start] {
        b';' => token(TokenKind::Semicolon, start + 1),
        b'(' => token(TokenKind::OpenParen, start + 1),
        b')' => token(TokenKind::CloseParen, start + 1),
        b'{' => token(TokenKind::OpenBrace, start + 1),
        b'}' => token(TokenKind::CloseBrace, start + 1),
        b'[' => token(TokenKind::OpenBracket, start + 1),
        b']' => token(TokenKind::CloseBracket, start + 1),
        b':' => token(TokenKind::Colon, start + 1),
        b'.' => token(TokenKind::Dot, start + 1),
        quote @ (b'\'' | b'"' | b'`') => token(TokenKind::Quoted, quoted_end(bytes, start, quote)),
        b'/' if rest.starts_with(b"//") => {
            token(TokenKind::Comment, line_comment_end(bytes, start))
        }
        b'/' if rest.starts_with(b"/*") => {
            token(TokenKind::Comment, block_comment_end(bytes, start))
        }
        b'$' => match bytes.get(start + 1) {
            Some(b'`') => token(TokenKind::Parameter, quoted_end(bytes, start + 1, b'`')),
            _ => token(TokenKind::Parameter, word_end(text, start + 1)),
        },
        byte if byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80 => {
            token(TokenKind::Word, word_end(text, start))
        }
        byte if byte.is_ascii_digit() => token(
            TokenKind::Other,
            // A number can have a fraction. A range such as `1..3` has two dots.
            run_end(bytes, start, is_word_byte),
        ),
        _ => token(TokenKind::Other, start + 1),
    }
}

/// Returns the tokens of `text`. White space is not a token.
pub(crate) fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let token = next_token(text, i);
        i = token.end;
        tokens.push(token);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(TokenKind, &str)> {
        tokenize(text)
            .into_iter()
            .map(|token| (token.kind, &text[token.start..token.end]))
            .collect()
    }

    #[test]
    fn reads_a_pattern_with_a_label_and_a_property() {
        use TokenKind::{CloseBrace, CloseParen, Colon, OpenBrace, OpenParen, Quoted, Word};

        assert_eq!(
            kinds("MATCH (p:Person {name: 'Ann'})"),
            [
                (Word, "MATCH"),
                (OpenParen, "("),
                (Word, "p"),
                (Colon, ":"),
                (Word, "Person"),
                (OpenBrace, "{"),
                (Word, "name"),
                (Colon, ":"),
                (Quoted, "'Ann'"),
                (CloseBrace, "}"),
                (CloseParen, ")"),
            ]
        );
    }

    #[test]
    fn a_string_ends_at_its_quote_and_a_backslash_escapes() {
        assert_eq!(
            kinds(r#"'it\'s; DELETE' "a\"b" x"#),
            [
                (TokenKind::Quoted, r"'it\'s; DELETE'"),
                (TokenKind::Quoted, r#""a\"b""#),
                (TokenKind::Word, "x"),
            ]
        );
    }

    #[test]
    fn a_name_in_backticks_is_not_a_word() {
        assert_eq!(
            kinds("(n:`DELETE ``all```)"),
            [
                (TokenKind::OpenParen, "("),
                (TokenKind::Word, "n"),
                (TokenKind::Colon, ":"),
                (TokenKind::Quoted, "`DELETE ``all```"),
                (TokenKind::CloseParen, ")"),
            ]
        );
    }

    #[test]
    fn comments_and_parameters_are_their_own_tokens() {
        assert_eq!(
            kinds("// DELETE\nRETURN $delete, $`a b` /* SET ; */ ;"),
            [
                (TokenKind::Comment, "// DELETE"),
                (TokenKind::Word, "RETURN"),
                (TokenKind::Parameter, "$delete"),
                (TokenKind::Other, ","),
                (TokenKind::Parameter, "$`a b`"),
                (TokenKind::Comment, "/* SET ; */"),
                (TokenKind::Semicolon, ";"),
            ]
        );
    }

    #[test]
    fn a_text_without_an_end_goes_to_the_end() {
        assert_eq!(kinds("RETURN 'a; b").len(), 2);
        assert_eq!(kinds("/* a ; b").len(), 1);
        assert_eq!(kinds("RETURN `a; b").len(), 2);
    }

    #[test]
    fn unicode_white_space_ends_a_word() {
        assert_eq!(
            kinds("DETACH\u{a0}DELETE n\u{3000}Ä"),
            [
                (TokenKind::Word, "DETACH"),
                (TokenKind::Word, "DELETE"),
                (TokenKind::Word, "n"),
                (TokenKind::Word, "Ä"),
            ]
        );
    }

    #[test]
    fn a_range_and_a_property_keep_their_dots() {
        assert_eq!(
            kinds("[*1..3] n.name"),
            [
                (TokenKind::OpenBracket, "["),
                (TokenKind::Other, "*"),
                (TokenKind::Other, "1"),
                (TokenKind::Dot, "."),
                (TokenKind::Dot, "."),
                (TokenKind::Other, "3"),
                (TokenKind::CloseBracket, "]"),
                (TokenKind::Word, "n"),
                (TokenKind::Dot, "."),
                (TokenKind::Word, "name"),
            ]
        );
    }
}

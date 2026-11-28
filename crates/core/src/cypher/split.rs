//! Splits a Cypher script into statements.

use super::lexer::{TokenKind, tokenize};
use crate::sql::Span;

/// Returns the statements of `text` in sequence. A semicolon ends a statement.
///
/// The splitter understands strings, names in backticks, and comments. It ignores a
/// statement that is empty or that contains only comments. The range of a statement
/// does not contain the semicolon.
#[must_use]
pub fn split_statements(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    // The first and the last token of the statement that is not a comment.
    let mut content: Option<(usize, usize)> = None;
    for token in tokenize(text) {
        match token.kind {
            TokenKind::Semicolon => {
                spans.extend(content.take().map(|(start, end)| Span { start, end }));
            }
            TokenKind::Comment => {}
            _ => {
                let start = content.map_or(token.start, |(start, _)| start);
                content = Some((start, token.end));
            }
        }
    }
    spans.extend(content.map(|(start, end)| Span { start, end }));
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statements(text: &str) -> Vec<&str> {
        split_statements(text)
            .into_iter()
            .map(|span| &text[span.start..span.end])
            .collect()
    }

    #[test]
    fn a_semicolon_ends_a_statement() {
        assert_eq!(
            statements("MATCH (n) RETURN n;\nMATCH (m:Movie)\nRETURN m.title ;"),
            ["MATCH (n) RETURN n", "MATCH (m:Movie)\nRETURN m.title"]
        );
    }

    #[test]
    fn a_statement_without_a_semicolon_is_one_statement() {
        assert_eq!(
            statements("MATCH (n)\n\nRETURN n"),
            ["MATCH (n)\n\nRETURN n"]
        );
    }

    #[test]
    fn a_semicolon_in_a_string_a_name_or_a_comment_does_not_split() {
        assert_eq!(
            statements("RETURN 'a;b', n.`x;y` // c;d\n/* e;f */ ;RETURN 2"),
            ["RETURN 'a;b', n.`x;y`", "RETURN 2"]
        );
    }

    #[test]
    fn empty_statements_and_comments_are_not_statements() {
        assert_eq!(
            statements(" ;; // only a comment\n ; RETURN 1 ;"),
            ["RETURN 1"]
        );
        assert!(statements("  \n/* nothing */").is_empty());
    }

    #[test]
    fn a_comment_before_a_statement_is_not_in_its_range() {
        let text = "// first\nRETURN 1 // last";

        assert_eq!(statements(text), ["RETURN 1"]);
    }
}

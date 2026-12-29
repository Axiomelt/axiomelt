//! The `json-spanned` crate provides an AST for JSON and JSONC-style input that preserves the original source code's span information.
//! This is useful for applications that need to provide detailed error messages or perform transformations on JSON data while
//! maintaining a connection to the original source code.

use chumsky::{Parser, error::Rich, input::IterInput, prelude::end, span::SimpleSpan, span::Span};

use crate::{
    lexer::{Token, lex_json},
    parser::{JsonValue, Spanned, parser},
};

pub mod lexer;
pub mod parser;

/// Parses a JSON string, recovering from syntax errors where possible.
///
/// Line (`//`) and block (`/* ... */`) comments are accepted as an input extension;
/// comments are not part of standard JSON.
///
/// Returns the (possibly partial) tree together with every error found. The tree is `Some` whenever
/// recovery produced one, so callers should check the error list rather than the `Option` to
/// decide whether the input was valid. Content after the root value is reported as an error.
///
/// # Arguments
///
/// * `input`: A string slice containing the JSON data to be parsed.
pub fn parse_json(input: &str) -> (Option<Spanned<JsonValue>>, Vec<Rich<'_, Token>>) {
    let tokens = lex_json(input).collect::<Vec<_>>();
    let (value, errors) = parser()
        .then_ignore(end())
        // `IterInput` rewinds by cloning its iterator, so it must be cheap to clone. A `vec::IntoIter` copies every
        // remaining token on each clone, which makes the whole parse quadratic.
        .parse(IterInput::new(
            tokens.iter().cloned(),
            SimpleSpan::new((), input.len()..input.len()),
        ))
        .into_output_errors();

    // The errors borrow the token buffer, which ends here, so they are made owned.
    (value, errors.into_iter().map(Rich::into_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_input_has_no_errors() {
        let (value, errors) = parse_json(r#"{"$value": 1}"#);
        assert!(errors.is_empty());
        let JsonValue::Object(members) = value.unwrap().value else {
            panic!("expected object");
        };
        assert_eq!(members[0].key.value, "$value");
    }

    #[test]
    fn comments_are_ignored_around_json_values() {
        let input = r#"
            // top-level comment
            {
                "url": "https://example.com/*not a comment*/",
                /* multi-line
                   comment */
                "value": 1 // trailing comment
            }
            /* trailing block comment */
        "#;
        let (value, errors) = parse_json(input);

        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
        let JsonValue::Object(members) = value.expect("expected parsed object").value else {
            panic!("expected object");
        };
        assert_eq!(
            members[0].value.value,
            JsonValue::String("https://example.com/*not a comment*/".into())
        );
        let JsonValue::Number(number) = &members[1].value.value else {
            panic!("expected number");
        };
        assert_eq!(number.as_u64(), Some(1));
    }

    #[test]
    fn parse_time_grows_linearly_with_input_size() {
        // This used to be quadratic: a 300 KB document took minutes. The bound is loose enough for a debug build
        // on a slow machine, and still far below the old cost.
        let members = (0..6000)
            .map(|i| format!(r#""k{i}": {{"$value": {{"a": [1, 2, 3], "b": "x"}}}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let input = format!("{{{members}}}");

        let started = std::time::Instant::now();
        let (value, errors) = parse_json(&input);

        assert!(errors.is_empty());
        assert!(value.is_some());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "parsing {} bytes took {:?}",
            input.len(),
            started.elapsed()
        );
    }

    #[test]
    fn trailing_content_is_an_error() {
        let (_, errors) = parse_json("{} garbage");
        assert!(!errors.is_empty());
    }

    #[test]
    fn recovery_returns_partial_tree_and_errors() {
        let (value, errors) = parse_json(r#"{"a": 1, "b": [1,, 2]}"#);
        assert!(value.is_some());
        assert!(!errors.is_empty());
    }

    #[test]
    fn unterminated_string_is_an_error() {
        let (_, errors) = parse_json(r#"{"a": "oops}"#);
        assert!(!errors.is_empty());
    }
}

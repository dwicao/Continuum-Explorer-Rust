//! Search query engine — faithful port of `SearchManager`'s
//! `tokenize` / `parseExpression` / `evaluateExpression` / `matchTerm`.
//!
//! Grammar (left-associative, no precedence, mirroring Kotlin):
//! tokens are `"quoted phrases"` or whitespace-separated words; sequences of
//! terms are combined left-to-right with explicit AND/OR/NOT or implicit AND.

use crate::classify::file_kind;

#[derive(Debug, Clone, PartialEq)]
pub enum SearchExpression {
    Term(String),
    And(Box<SearchExpression>, Box<SearchExpression>),
    Or(Box<SearchExpression>, Box<SearchExpression>),
    Not(Box<SearchExpression>, Box<SearchExpression>),
}

/// Kotlin regex: `"([^"]*)"|(\S+)` — quoted phrase or non-whitespace run.
pub fn tokenize(query: &str) -> Vec<String> {
    let chars: Vec<char> = query.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == '"' {
            i += 1;
            let start = i;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
            if i < chars.len() {
                i += 1; // closing quote
            }
        } else {
            let start = i;
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect());
        }
    }
    tokens
}

pub fn parse_query(query: &str) -> SearchExpression {
    let tokens = tokenize(query);
    if tokens.is_empty() {
        return SearchExpression::Term(String::new());
    }
    parse_expression(&tokens)
}

fn parse_expression(tokens: &[String]) -> SearchExpression {
    if tokens.is_empty() {
        return SearchExpression::Term(String::new());
    }
    let mut current = SearchExpression::Term(tokens[0].clone());
    let mut i = 1usize;
    while i < tokens.len() {
        let op = tokens[i].to_uppercase();
        if op == "AND" || op == "OR" || op == "NOT" {
            if i + 1 < tokens.len() {
                let next = SearchExpression::Term(tokens[i + 1].clone());
                current = match op.as_str() {
                    "AND" => SearchExpression::And(Box::new(current), Box::new(next)),
                    "OR" => SearchExpression::Or(Box::new(current), Box::new(next)),
                    _ => SearchExpression::Not(Box::new(current), Box::new(next)),
                };
                i += 2;
            } else {
                break;
            }
        } else {
            // Implicit AND
            let next = SearchExpression::Term(tokens[i].clone());
            current = SearchExpression::And(Box::new(current), Box::new(next));
            i += 1;
        }
    }
    current
}

/// Wildcard match for `*` (any run) and `?` (single char), anchored both ends —
/// the Kotlin code builds a regex `^...$` from the term; this implements the
/// same semantics without a regex engine. Inputs are already lowercased.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    // Classic two-pointer wildcard match with backtracking.
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut star_text) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            star_text = ti;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            star_text += 1;
            ti = star_text;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Port of `matchTerm`. `mime_from_ext` = platform lookup fallback
/// (Kotlin: `MimeTypeMap.getMimeTypeFromExtension`).
pub fn match_term(
    name: &str,
    is_directory: bool,
    mime_type: Option<&str>,
    mime_from_ext: Option<&str>,
    term: &str,
) -> bool {
    let lower_term = term.to_lowercase();
    if let Some(kind) = lower_term.strip_prefix("kind:") {
        let kind = kind.to_lowercase();
        let file_kind_str = file_kind(name, is_directory, mime_type, mime_from_ext);
        return file_kind_str == kind || file_kind_str.contains(&kind);
    }
    if lower_term.contains('*') || lower_term.contains('?') {
        return glob_match(&lower_term, &name.to_lowercase());
    }
    name.to_lowercase().contains(&lower_term)
}

pub fn evaluate(
    expr: &SearchExpression,
    name: &str,
    is_directory: bool,
    mime_type: Option<&str>,
    mime_from_ext: Option<&str>,
) -> bool {
    match expr {
        SearchExpression::Term(term) => match_term(name, is_directory, mime_type, mime_from_ext, term),
        SearchExpression::And(left, right) => {
            evaluate(left, name, is_directory, mime_type, mime_from_ext)
                && evaluate(right, name, is_directory, mime_type, mime_from_ext)
        }
        SearchExpression::Or(left, right) => {
            evaluate(left, name, is_directory, mime_type, mime_from_ext)
                || evaluate(right, name, is_directory, mime_type, mime_from_ext)
        }
        SearchExpression::Not(left, right) => {
            evaluate(left, name, is_directory, mime_type, mime_from_ext)
                && !evaluate(right, name, is_directory, mime_type, mime_from_ext)
        }
    }
}

/// Batch filter (wave-2 perf): parses the query ONCE and evaluates it
/// against many entries — the JNI bridge uses this instead of one call
/// (and one parse) per file. `mime_from_ext` is None here, so `kind:`
/// terms follow the extension classification only; Kotlin keeps its
/// MimeTypeMap-aware evaluation for `kind:` queries.
pub fn filter_batch(
    names: &[String],
    is_dirs: &[bool],
    mime_types: &[Option<String>],
    query: &str,
) -> Vec<bool> {
    let expr = parse_query(query);
    let n = names.len().min(is_dirs.len()).min(mime_types.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(evaluate(
            &expr,
            &names[i],
            is_dirs[i],
            mime_types[i].as_deref(),
            None,
        ));
    }
    out
}

/// One-shot helper used by the JNI bridge: parse `query` and test one file.
pub fn matches(
    name: &str,
    is_directory: bool,
    mime_type: Option<&str>,
    mime_from_ext: Option<&str>,
    query: &str,
) -> bool {
    let expr = parse_query(query);
    evaluate(&expr, name, is_directory, mime_type, mime_from_ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(name: &str, q: &str) -> bool {
        matches(name, false, None, None, q)
    }

    #[test]
    fn tokenizer_quotes() {
        assert_eq!(tokenize("\"my file\" AND txt"), vec!["my file", "AND", "txt"]);
        assert!(tokenize("  ").is_empty());
    }

    #[test]
    fn implicit_and_and_not() {
        assert!(m("holiday photo.jpg", "holiday photo"));
        assert!(!m("holiday photo.jpg", "holiday video"));
        assert!(m("report.pdf", "report NOT photo"));
        assert!(!m("report photo.pdf", "report NOT photo"));
        assert!(m("anything.txt", "zzz OR anything"));
    }

    #[test]
    fn quoted_phrase_and_glob() {
        assert!(m("my file.txt", "\"my file\""));
        assert!(m("abc123.txt", "abc*.txt"));
        assert!(m("abc1.txt", "abc?.txt"));
        assert!(!m("abc12.txt", "abc?.txt"));
    }

    #[test]
    fn kind_terms() {
        assert!(matches("song.mp3", false, None, None, "kind:audio"));
        assert!(matches("pic.png", false, None, None, "kind:image"));
        assert!(!matches("pic.png", false, None, None, "kind:video"));
        assert!(matches("dir", true, None, None, "kind:folder"));
    }

    #[test]
    fn batch_filter_parses_once() {
        let names = vec!["holiday.jpg".to_string(), "report.pdf".to_string(), "holiday-notes.txt".to_string()];
        let dirs = vec![false, false, false];
        let mimes = vec![None, None, None];
        assert_eq!(
            filter_batch(&names, &dirs, &mimes, "holiday"),
            vec![true, false, true]
        );
        assert_eq!(
            filter_batch(&names, &dirs, &mimes, "holiday NOT jpg"),
            vec![false, false, true]
        );
    }

    #[test]
    fn empty_query_matches_all() {
        assert!(m("whatever", ""));
    }
}

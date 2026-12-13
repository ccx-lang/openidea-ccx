//! CCX highlighting, structure and folding.
//!
//! CCX keeps C's shape, so this lexer covers the C family's tokens as well:
//! the IDE's C mode cannot be used here, because asking for one (`ui-mode`)
//! stops the editor from requesting a plugin's highlights at all.
//!
//! On top of C it knows CCX's own vocabulary: the C23 spellings CCX adopts
//! (`bool`, `true`, `false`, `nullptr`, `static_assert`, `alignof`,
//! `offsetof`, `unreachable`), `foreach`, the module words, the `#` directives
//! (`#attr[...]`, `#test`, `#mutate[...]`) and the managed-heap type prefixes
//! `heap`, `weak` and `span` — which are keywords only where an element type
//! can follow, as the language reference describes (`span(1)` is a call).

use openidea_plugin::syntax::{Fold, Highlight, SyntaxProvider, Token, bracket_folds};
use openidea_plugin::{Error, Invocation, Plugin, register_plugin};
use std::ops::Range;

#[derive(Default)]
pub struct Ccx;

impl Plugin for Ccx {
    fn run_command(&mut self, id: &str, _: &Invocation, _: Option<&str>) -> Result<Option<String>, Error> {
        Err(Error::NotFound(id.into()))
    }
}

impl SyntaxProvider for Ccx {
    fn highlights(&mut self, _language: &str, text: &str) -> Vec<Token> {
        lex(text).tokens
    }

    fn folding(&mut self, _language: &str, text: &str) -> Vec<Fold> {
        let lexed = lex(text);
        bracket_folds(text, b'{', b'}', &lexed.literals)
    }
}

register_plugin!(Ccx, syntax);

struct Lexed {
    tokens: Vec<Token>,
    /// Strings and comments, in order: braces inside them do not fold.
    literals: Vec<Range<usize>>,
}

fn token(range: Range<usize>, kind: Highlight) -> Token {
    Token { range, kind }
}

fn lex(text: &str) -> Lexed {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut literals = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(next) = bytes.get(i + 1) {
            if byte == b'/' && *next == b'/' {
                let end = line_end(bytes, i);
                tokens.push(token(i..end, Highlight::Comment));
                literals.push(i..end);
                i = end;
                continue;
            }
            if byte == b'/' && *next == b'*' {
                let end = block_comment_end(bytes, i);
                tokens.push(token(i..end, Highlight::Comment));
                literals.push(i..end);
                i = end;
                continue;
            }
        }
        match byte {
            b'"' | b'\'' => {
                let end = quoted_end(bytes, i, byte);
                tokens.push(token(i..end, Highlight::String));
                literals.push(i..end);
                i = end;
            }
            b'#' => {
                let end = directive_end(bytes, i);
                tokens.push(token(i..end, Highlight::Attribute));
                i = end;
            }
            b'0'..=b'9' => {
                let end = number_end(bytes, i);
                tokens.push(token(i..end, Highlight::Number));
                i = end;
            }
            b'_' | b'a'..=b'z' | b'A'..=b'Z' => {
                let end = word_end(bytes, i);
                let word = &text[i..end];
                let kind = if is_primitive_type(word) {
                    // The C mode draws `int` with the builtin colour, not the keyword one.
                    Some(Highlight::Builtin)
                } else if is_keyword(word) || (is_type_prefix(word) && starts_element_type(bytes, end)) {
                    Some(Highlight::Keyword)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    tokens.push(token(i..end, kind));
                }
                i = end;
            }
            _ => i += 1,
        }
    }
    Lexed { tokens, literals }
}

fn is_ident_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

fn word_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while bytes.get(i).is_some_and(|b| is_ident_byte(*b)) {
        i += 1;
    }
    i
}

/// C's elementary types. The C mode paints these with the builtin colour
/// (`PrimitiveType` is `standard(typeName)` in its grammar), which is one of
/// the few colours it keeps apart from keywords — so keep it.
fn is_primitive_type(word: &str) -> bool {
    matches!(
        word,
        "void" | "char" | "short" | "int" | "long" | "float" | "double" | "signed" | "unsigned" | "bool" | "_Bool"
    )
}

/// C's keywords (minus the C11 spellings CCX retired) plus CCX's own.
///
/// The IDE draws every keyword flavour — statement, modifier, definition,
/// operator — in one colour, so this is a single class on purpose; only types
/// and literals are set apart from it.
fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        // Storage, qualifiers, declarations and statements: unchanged from C.
        "auto"
            | "break"
            | "case"
            | "const"
            | "continue"
            | "default"
            | "do"
            | "else"
            | "enum"
            | "extern"
            | "for"
            | "goto"
            | "if"
            | "inline"
            | "register"
            | "restrict"
            | "return"
            | "sizeof"
            | "static"
            | "struct"
            | "switch"
            | "typedef"
            | "union"
            | "volatile"
            | "while"
            // C23 spellings CCX adopts. `true`, `false` and `nullptr` are
            // literals, which the IDE paints in the keyword colour.
            | "true"
            | "false"
            | "nullptr"
            | "static_assert"
            | "alignof"
            | "offsetof"
            | "unreachable"
            // CCX's own.
            | "foreach"
            | "module"
            | "import"
            | "as"
            | "export"
            | "impl"
    )
}

/// `heap`, `weak` and `span` are not keywords: they prefix a managed type only
/// where one can follow, and stay ordinary identifiers everywhere else.
fn is_type_prefix(word: &str) -> bool {
    matches!(word, "heap" | "weak" | "span")
}

/// Whether an element type can begin at `from`: an identifier or a `*`. A `(`
/// there makes it a call instead (`span(1)` calls the function `span`).
fn starts_element_type(bytes: &[u8], from: usize) -> bool {
    let mut i = from;
    while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
        i += 1;
    }
    bytes.get(i).is_some_and(|b| matches!(b, b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'*'))
}

fn line_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while bytes.get(i).is_some_and(|b| *b != b'\n') {
        i += 1;
    }
    i
}

fn block_comment_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    while i < bytes.len() {
        if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
            return i + 2;
        }
        i += 1;
    }
    bytes.len()
}

/// A quoted literal. An unterminated one stops at the newline, so a stray
/// quote cannot paint the rest of the file.
fn quoted_end(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\n' => return i,
            b if b == quote => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// `#attr[...]`, `#test`, `#mutate[...]`: `#`, the name, then an optional
/// bracketed list on the same line.
fn directive_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while bytes.get(i).is_some_and(|b| *b == b' ' || *b == b'\t') {
        i += 1;
    }
    if !bytes.get(i).is_some_and(|b| matches!(b, b'_' | b'a'..=b'z' | b'A'..=b'Z')) {
        return start + 1;
    }
    let name_end = word_end(bytes, i);
    let mut j = name_end;
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) != Some(&b'[') {
        return name_end;
    }
    let mut depth = 0usize;
    while j < bytes.len() && bytes[j] != b'\n' {
        match bytes[j] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    name_end
}

fn number_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut hex = false;
    if bytes[i] == b'0' && matches!(bytes.get(i + 1), Some(b'x' | b'X')) {
        hex = true;
        i += 2;
    }
    while bytes.get(i).is_some_and(|b| if hex { b.is_ascii_hexdigit() } else { b.is_ascii_digit() }) {
        i += 1;
    }
    if !hex {
        // A fraction only when a digit follows, so `1..2` keeps its dots.
        if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit()) {
            i += 1;
            while bytes.get(i).is_some_and(|b| b.is_ascii_digit()) {
                i += 1;
            }
        }
        if matches!(bytes.get(i), Some(b'e' | b'E')) {
            let mut j = i + 1;
            if matches!(bytes.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if bytes.get(j).is_some_and(|b| b.is_ascii_digit()) {
                i = j;
                while bytes.get(i).is_some_and(|b| b.is_ascii_digit()) {
                    i += 1;
                }
            }
        }
    }
    // `u`, `ull`, `f`, …: at most one run of them.
    while bytes.get(i).is_some_and(|b| matches!(b, b'u' | b'U' | b'l' | b'L' | b'f' | b'F')) {
        i += 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(&str, Highlight)> {
        lex(text).tokens.into_iter().map(|t| (&text[t.range], t.kind)).collect()
    }

    /// Only the keywords: what the C mode would colour, or fail to.
    fn keywords(text: &str) -> Vec<&str> {
        kinds(text).into_iter().filter(|(_, k)| *k == Highlight::Keyword).map(|(t, _)| t).collect()
    }

    /// Elementary types, drawn with the builtin colour (not the keyword one).
    fn types(text: &str) -> Vec<&str> {
        kinds(text).into_iter().filter(|(_, k)| *k == Highlight::Builtin).map(|(t, _)| t).collect()
    }

    fn attributes(text: &str) -> Vec<&str> {
        kinds(text).into_iter().filter(|(_, k)| *k == Highlight::Attribute).map(|(t, _)| t).collect()
    }

    #[test]
    fn types_and_keywords_keep_the_c_modes_two_colours() {
        // The bug this guards: `int` shared the keyword colour, so a file read
        // as one flat colour. The C mode draws elementary types as builtins.
        assert_eq!(
            kinds("static const int n = 3;"),
            [
                ("static", Highlight::Keyword),
                ("const", Highlight::Keyword),
                ("int", Highlight::Builtin),
                ("3", Highlight::Number),
            ]
        );
        assert_eq!(
            kinds("void f(char c, unsigned int n) {}"),
            [
                ("void", Highlight::Builtin),
                ("char", Highlight::Builtin),
                ("unsigned", Highlight::Builtin),
                ("int", Highlight::Builtin),
            ]
        );
    }

    #[test]
    fn c23_spellings_ccx_adopts() {
        // `bool` is a type; the literals keep the keyword colour, as in C.
        assert_eq!(types("bool ok = true;"), ["bool"]);
        assert_eq!(keywords("bool ok = true;"), ["true"]);
        assert_eq!(
            kinds("nullptr; static_assert(1);"),
            [("nullptr", Highlight::Keyword), ("static_assert", Highlight::Keyword), ("1", Highlight::Number),]
        );
    }

    #[test]
    fn ccx_vocabulary_the_c_mode_lacks() {
        assert_eq!(kinds("foreach (x in xs) {}"), [("foreach", Highlight::Keyword)]);
        assert_eq!(
            kinds("export module m; import n as o; impl s;"),
            [
                ("export", Highlight::Keyword),
                ("module", Highlight::Keyword),
                ("import", Highlight::Keyword),
                ("as", Highlight::Keyword),
                ("impl", Highlight::Keyword),
            ]
        );
    }

    #[test]
    fn heap_prefixes_colour_a_type_but_not_a_name_or_a_call() {
        // A type: `span int view`, `heap Point* p`, `weak heap Node* n`.
        assert_eq!(keywords("span int view = f();"), ["span"]);
        assert_eq!(types("span int view = f();"), ["int"]);
        assert_eq!(keywords("heap Point* p;"), ["heap"]);
        assert_eq!(keywords("weak heap Node* n;"), ["weak", "heap"]);
        // Not a type: a call, an assignment, a member, a parameter, a name.
        assert!(keywords("span(1);").is_empty());
        assert!(keywords("heap = 5;").is_empty());
        assert!(keywords("x.heap = 5;").is_empty());
        assert!(keywords("int span;").is_empty());
        assert_eq!(types("int span;"), ["int"]);
    }

    #[test]
    fn directives_are_attributes() {
        assert_eq!(attributes("#attr[noreturn]\nvoid stop(void) {}"), ["#attr[noreturn]"]);
        assert_eq!(attributes("#test void t(void) {}"), ["#test"]);
        assert_eq!(attributes("#mutate[module m, f] void t(void) {}"), ["#mutate[module m, f]"]);
        // An unterminated list ends at the name, not at the end of the file.
        assert_eq!(attributes("#attr[void f(void) {}"), ["#attr"]);
    }

    #[test]
    fn strings_comments_and_numbers() {
        assert_eq!(
            kinds("// note\n\"a\\\"b\" 'c' 0x1F 1.5e3f 7ull"),
            [
                ("// note", Highlight::Comment),
                ("\"a\\\"b\"", Highlight::String),
                ("'c'", Highlight::String),
                ("0x1F", Highlight::Number),
                ("1.5e3f", Highlight::Number),
                ("7ull", Highlight::Number),
            ]
        );
        assert_eq!(kinds("/* one\ntwo */ x"), [("/* one\ntwo */", Highlight::Comment)]);
    }

    #[test]
    fn an_unterminated_string_stops_at_the_newline() {
        assert_eq!(kinds("\"oops\nint x;"), [("\"oops", Highlight::String), ("int", Highlight::Builtin),]);
    }

    #[test]
    fn braces_in_strings_and_comments_do_not_fold() {
        let text = "void f(void) {\n  char* s = \"{\";\n  // }\n  g();\n}\n";
        let folds = Ccx.folding("ccx", text);
        assert_eq!(folds.len(), 1);
        assert_eq!((folds[0].start_line, folds[0].end_line), (0, 4));
    }
}

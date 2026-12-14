//! CCX highlighting, structure and folding.
//!
//! CCX keeps C's shape, so this lexer covers the C family's tokens as well:
//! the IDE's C mode cannot be used here, because asking for one (`ui-mode`)
//! stops the editor from requesting a plugin's highlights at all.
//!
//! Colours follow what the C mode does. That mode highlights through
//! lezer-cpp and the IDE's highlight style (`src/editor/core/cm/highlight.ts`),
//! which the tokens here aim at:
//!
//! | what the C mode calls it | tag | this lexer's `Highlight` |
//! | --- | --- | --- |
//! | `PrimitiveType` | `standard(typeName)` | [`Highlight::Builtin`] |
//! | every keyword flavour | `keyword`… | [`Highlight::Keyword`] |
//! | `FunctionDeclarator/Identifier` | `function(definition(…))` | [`Highlight::Function`] |
//! | `CallExpression/Identifier` | `function(variableName)` | [`Highlight::FunctionCall`] |
//! | `FieldIdentifier` | `propertyName` | [`Highlight::Property`] |
//!
//! On top of C it knows CCX's own vocabulary: the C23 spellings CCX adopts
//! (`bool`, `true`, `false`, `nullptr`, `static_assert`, `alignof`,
//! `offsetof`, `unreachable`), `foreach`, the module words, the `#` directives
//! (`#attr[...]`, `#test`, `#mutate[...]`) and the managed-heap type prefixes
//! `heap`, `weak` and `span` — which are prefixes only where an element type
//! can follow, as the language reference describes (`span(1)` is a call).
//!
//! The annotations and those prefixes get the annotation colour (the IDE's
//! `decorator`), so what CCX adds reads differently from C's keywords.
//!
//! # Which classes actually show
//!
//! The editor's palette sets `--syn-type`, `--syn-variable`, `--syn-function-call`
//! and `--syn-namespace` to `--fg-editor` — the text colour — in both Islands
//! themes, so those four look like plain text. Naming a class that is invisible
//! buys nothing, which is why a qualified name (below) uses `Function` and
//! `Builtin` instead of `FunctionCall` and `Type`:
//!
//! | class | Islands Dark | Islands Light | shows |
//! | --- | --- | --- | --- |
//! | `function` | `#7cc0ff` | `#00627a` | yes |
//! | `builtin` | `#b0b0f0` | `#000080` | yes |
//! | `property`, `constant` | `#e0a0d6` | `#871094` | yes |
//! | `attribute`, `macro` | `#d6d17a` | `#9e880d` | yes |
//! | `type`, `variable`, `function-call`, `namespace` | `#e3e4e8` | `#080808` | no — the text colour |
//!
//! A plain `f()` therefore stays `FunctionCall` (uncoloured, as in the C mode),
//! while `abi::memcpy()` is `Function`: reaching into another module is what
//! those calls have in common, and the colour makes them visible.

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

register_plugin!(Ccx, syntax, providers);

mod navigation;
mod syntax;

/// The tokens of `text`, for `cargo run --example tokens`: the same list
/// `highlights` returns, without the plugin runtime.
pub fn tokens(text: &str) -> Vec<Token> {
    lex(text).tokens
}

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
    // `module app.main;` is a path, not a field access: while a statement
    // names a module or an import, its dots stay plain.
    let mut module_path = false;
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
            // `x.field` and `x->field`: the C mode tags a field as a property.
            b'.' | b'>'
                if (byte == b'.' || i > 0 && bytes[i - 1] == b'-') && !module_path && starts_word(bytes, i + 1) =>
            {
                let end = word_end(bytes, i + 1);
                tokens.push(token(i + 1..end, Highlight::Property));
                i = end;
            }
            b'_' | b'a'..=b'z' | b'A'..=b'Z' => {
                let end = word_end(bytes, i);
                let word = &text[i..end];
                if matches!(word, "module" | "import") {
                    module_path = true;
                }
                let kind = if starts_qualifier(bytes, end) {
                    // The left of `::` names a module: `abi::memcpy`.
                    Some(Highlight::Namespace)
                } else if after_qualifier(bytes, i) {
                    qualified_kind(bytes, text, i, end)
                } else {
                    word_kind(bytes, text, i, end)
                };
                if let Some(kind) = kind {
                    tokens.push(token(i..end, kind));
                }
                i = end;
            }
            _ => {
                if matches!(byte, b'\n' | b';') {
                    module_path = false;
                }
                i += 1;
            }
        }
    }
    Lexed { tokens, literals }
}

/// `abi::` — a word before `::` names a module (`qualified-name =
/// identifier [ "::" identifier ]` in the language reference: one level).
fn starts_qualifier(bytes: &[u8], from: usize) -> bool {
    let mut i = from;
    while bytes.get(i).is_some_and(|b| *b == b' ' || *b == b'\t') {
        i += 1;
    }
    bytes.get(i) == Some(&b':') && bytes.get(i + 1) == Some(&b':')
}

/// Whether the word at `start` follows a `::`.
fn after_qualifier(bytes: &[u8], start: usize) -> bool {
    let mut i = start;
    while i > 0 && matches!(bytes[i - 1], b' ' | b'\t') {
        i -= 1;
    }
    i >= 2 && bytes[i - 1] == b':' && bytes[i - 2] == b':'
}

/// The right of `::`. CCX lets one qualifier reach a module's exported
/// functions, objects, enum constants and typedef names, and the exporting
/// module is another file — so this goes by shape. The numbers come from the
/// 54k lines of CCX in `vm-build`: 6,400 of these are followed by `(`, 3,037 by
/// `*`, 1,482 by `)` — a cast, which a "a name follows" test alone missed.
///
/// `Function` and `Builtin` rather than `FunctionCall` and `Type`: the IDE
/// paints those two as the editor foreground, so a qualified name would show
/// no colour at all (see the module docs).
fn qualified_kind(bytes: &[u8], text: &str, start: usize, end: usize) -> Option<Highlight> {
    let word = &text[start..end];
    if is_primitive_type(word) || is_keyword(word) {
        return word_kind(bytes, text, start, end);
    }
    // `abi::memcpy(` — a call into another module.
    if starts_call(bytes, end) {
        return Some(Highlight::Function);
    }
    // Before a name or a `*` it is a type: `types::BSS region`, `types::Foo*`.
    if word_before(bytes, text, start).is_some_and(|w| matches!(w, "struct" | "union" | "enum"))
        || starts_declared_name(bytes, end)
    {
        return Some(Highlight::Builtin);
    }
    if is_constant_name(word) {
        return Some(Highlight::Constant);
    }
    // The naming conventions carry the rest, which is what covers casts and
    // `sizeof`: `(types::uint64_t)x`, `sizeof source::Location`.
    if looks_like_type(word) {
        return Some(Highlight::Builtin);
    }
    Some(Highlight::Variable)
}

/// `Location` or `size_t`: the two ways the CCX sources name a type
/// (`types::Location` 4,519 times, `types::size_t` 1,333).
fn looks_like_type(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_uppercase()) || (word.len() > 2 && word.ends_with("_t"))
}

/// The word before `start`, skipping blanks: `struct` in `struct lib::Counter`.
fn word_before<'a>(bytes: &[u8], text: &'a str, start: usize) -> Option<&'a str> {
    let mut i = start;
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    if i == 0 || !is_ident_byte(bytes[i - 1]) {
        return None;
    }
    let end = i;
    let mut begin = end;
    while begin > 0 && is_ident_byte(bytes[begin - 1]) {
        begin -= 1;
    }
    Some(&text[begin..end])
}

/// Whether what follows `from` begins a declared name — an identifier or a
/// `*`. In `types::BSS region` that is `region`, so `BSS` reads as a type.
fn starts_declared_name(bytes: &[u8], from: usize) -> bool {
    let mut i = from;
    while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
        i += 1;
    }
    bytes.get(i).is_some_and(|b| matches!(b, b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'*'))
}

/// `MODE_ON`, `BSS`: C's enum-constant convention.
fn is_constant_name(word: &str) -> bool {
    word.chars().any(|c| c.is_ascii_uppercase())
        && word.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The colour of the word at `start..end`, or `None` for a plain identifier,
/// which the C mode leaves in the text colour.
fn word_kind(bytes: &[u8], text: &str, start: usize, end: usize) -> Option<Highlight> {
    let word = &text[start..end];
    if is_primitive_type(word) {
        // `PrimitiveType` is `standard(typeName)` in the C grammar: the builtin colour.
        return Some(Highlight::Builtin);
    }
    if is_keyword(word) {
        return Some(Highlight::Keyword);
    }
    if is_type_prefix(word) && starts_element_type(bytes, end) {
        // CCX's managed types get the annotation colour, so they stand out
        // from C's keywords in both themes.
        return Some(Highlight::Attribute);
    }
    if starts_call(bytes, end) {
        // A name before `(`: the C mode splits a declarator from a call with
        // its parse tree, a lexer with the words before it.
        let kind = if declares_function(bytes, text, start) { Highlight::Function } else { Highlight::FunctionCall };
        return Some(kind);
    }
    None
}

fn is_ident_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

fn starts_word(bytes: &[u8], from: usize) -> bool {
    bytes.get(from).is_some_and(|b| matches!(b, b'_' | b'a'..=b'z' | b'A'..=b'Z'))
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
/// operator — in one colour, so this is a single class on purpose; only types,
/// literals and the two roles a name can take are set apart from it.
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

/// Whether an element type can begin at `from`: a word or a `*`. A `(` there
/// makes it a call instead (`span(1)` calls the function `span`).
fn starts_element_type(bytes: &[u8], from: usize) -> bool {
    let mut i = from;
    while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
        i += 1;
    }
    bytes.get(i).is_some_and(|b| matches!(b, b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'*'))
}

/// Whether a `(` follows at `from`, ignoring blanks: a call or a declarator.
fn starts_call(bytes: &[u8], from: usize) -> bool {
    let mut i = from;
    while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
        i += 1;
    }
    bytes.get(i) == Some(&b'(')
}

/// Whether the name at `start` declares a function rather than calling one:
/// `int f(`, `char* f(`, `struct Point f(` say yes; `x = f(`, `return f(`,
/// `g(f(` say no. Two words back is enough — `struct Point make(`.
fn declares_function(bytes: &[u8], text: &str, start: usize) -> bool {
    let mut i = start;
    let mut seen = 0;
    while i > 0 {
        i -= 1;
        let byte = bytes[i];
        if matches!(byte, b'\n' | b';' | b'{' | b'}' | b'(' | b',' | b'=' | b'[') {
            return false;
        }
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'*' {
            return true;
        }
        if !is_ident_byte(byte) {
            return false;
        }
        let mut begin = i;
        while begin > 0 && is_ident_byte(bytes[begin - 1]) {
            begin -= 1;
        }
        let word = &text[begin..=i];
        if is_primitive_type(word)
            || is_type_prefix(word)
            || matches!(word, "struct" | "union" | "enum")
            // A typedef'd return type names no builtin: `export U64 now(void)`
            // is a declaration, and its name would otherwise read as a call.
            || looks_like_type(word)
        {
            return true;
        }
        seen += 1;
        if seen >= 2 {
            return false;
        }
        i = begin;
    }
    false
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
///
/// Escapes inside it are not a second token: `Token`s must not overlap, so the
/// nesting the C mode gets from decorations is out of reach here.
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
    if !starts_word(bytes, i) {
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

    fn only(text: &str, kind: Highlight) -> Vec<&str> {
        kinds(text).into_iter().filter(|(_, k)| *k == kind).map(|(t, _)| t).collect()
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
        assert_eq!(only("void f(char c, unsigned int n) {}", Highlight::Builtin), ["void", "char", "unsigned", "int"]);
    }

    #[test]
    fn c23_spellings_ccx_adopts() {
        // `bool` is a type; the literals keep the keyword colour, as in C.
        assert_eq!(only("bool ok = true;", Highlight::Builtin), ["bool"]);
        assert_eq!(only("bool ok = true;", Highlight::Keyword), ["true"]);
        assert_eq!(
            kinds("nullptr; static_assert(1);"),
            [("nullptr", Highlight::Keyword), ("static_assert", Highlight::Keyword), ("1", Highlight::Number),]
        );
    }

    #[test]
    fn ccx_keywords_the_c_mode_lacks() {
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
    fn ccx_extensions_are_not_keyword_coloured() {
        // The point of the split: what CCX adds reads differently from C.
        assert_eq!(only("#attr[noreturn]\nvoid stop(void) {}", Highlight::Attribute), ["#attr[noreturn]"]);
        assert_eq!(only("#test void t(void) {}", Highlight::Attribute), ["#test"]);
        assert_eq!(only("#mutate[module m, f] void t(void) {}", Highlight::Attribute), ["#mutate[module m, f]"]);
        // An unterminated list ends at the name, not at the end of the file.
        assert_eq!(only("#attr[void f(void) {}", Highlight::Attribute), ["#attr"]);
        assert_eq!(only("weak heap Node* n;", Highlight::Attribute), ["weak", "heap"]);
        assert_eq!(only("span int view = f();", Highlight::Attribute), ["span"]);
    }

    #[test]
    fn heap_prefixes_colour_a_type_but_not_a_name_or_a_call() {
        // A prefix where an element type follows.
        assert_eq!(only("heap Point* p;", Highlight::Attribute), ["heap"]);
        assert_eq!(only("span int view = f();", Highlight::Builtin), ["int"]);
        // Not a prefix: a call, an assignment, a member, a name.
        assert_eq!(only("span(1);", Highlight::Attribute), [] as [&str; 0]);
        assert_eq!(only("span(1);", Highlight::FunctionCall), ["span"]);
        assert_eq!(only("heap = 5;", Highlight::Attribute), [] as [&str; 0]);
        assert_eq!(only("int span;", Highlight::Attribute), [] as [&str; 0]);
        // A field keeps the property colour, as `x.heap` is a member.
        assert_eq!(only("x.heap = 5;", Highlight::Property), ["heap"]);
    }

    #[test]
    fn functions_fields_and_calls_follow_the_c_modes_tags() {
        // Declarators: after a type, a `*`, or `struct X`.
        assert_eq!(only("void f(void) {}", Highlight::Function), ["f"]);
        assert_eq!(only("char* make(int n) { return 0; }", Highlight::Function), ["make"]);
        assert_eq!(only("struct Point make(void);", Highlight::Function), ["make"]);
        // Calls: after `=`, `return`, `(`, or at the start of a statement.
        assert_eq!(only("x = f(1);", Highlight::FunctionCall), ["f"]);
        assert_eq!(only("return f(1);", Highlight::FunctionCall), ["f"]);
        assert_eq!(only("g(h(1));", Highlight::FunctionCall), ["g", "h"]);
        // A control keyword never reads as a call, and keywords do not double up.
        assert_eq!(only("if (x) { for (;;) {} }", Highlight::FunctionCall), [] as [&str; 0]);
        // Fields through `.` and `->`.
        assert_eq!(only("p.x = q->y;", Highlight::Property), ["x", "y"]);
        // A module path is not a field access.
        assert_eq!(only("module app.main;", Highlight::Property), [] as [&str; 0]);
        assert_eq!(only("export module app.main;", Highlight::Property), [] as [&str; 0]);
        assert_eq!(only("import app.util as u;", Highlight::Property), [] as [&str; 0]);
        // The next statement starts fresh.
        assert_eq!(only("module a.b;\nx.y;", Highlight::Property), ["y"]);
        assert_eq!(only("1.5;", Highlight::Property), [] as [&str; 0]);
    }

    #[test]
    fn a_typedefd_return_type_declares_the_function() {
        // `U64` and `Count` are typedefs, so the name after them is a
        // declaration, not a call. The bug this guards: the name read as a call
        // and lost the function colour entirely.
        assert_eq!(only("export U64 now(void) { return 0; }", Highlight::Function), ["now"]);
        assert_eq!(only("Count get(void) const { return 1; }", Highlight::Function), ["get"]);
        // A call site is unaffected.
        assert_eq!(only("x = f(1);", Highlight::FunctionCall), ["f"]);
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
    fn tokens_never_overlap() {
        // The SDK requires it (the IDE sorts them into decorations), and it is
        // the reason escapes inside a string are not a second token.
        let text = "#attr[noreturn]\nimport a.b as u;\nstruct P { int x; };\nweak heap P* m(int n) {\n  P* p = heap P[1];\n  p->x = n;\n  span int v = view;\n  span(1);\n  g(h(v));\n  char* s = \"a\\\\\\\"{\";\n  // } \\\"\n  return p;\n}\n";
        let tokens = lex(text).tokens;
        for pair in tokens.windows(2) {
            assert!(pair[0].range.end <= pair[1].range.start, "{:?} overlaps {:?}", pair[0], pair[1]);
        }
        for token in &tokens {
            assert!(token.range.start < token.range.end, "{token:?} is empty");
            assert!(text.is_char_boundary(token.range.start) && text.is_char_boundary(token.range.end));
        }
    }

    #[test]
    fn qualified_names_colour_both_sides() {
        // The left names a module, so it is a namespace.
        assert_eq!(only("abi::memcpy(d, s, n);", Highlight::Namespace), ["abi"]);
        // The right is shaped by what it is: a call, a type, a constant, a variable.
        assert_eq!(only("abi::memcpy(d, s, n);", Highlight::Function), ["memcpy"]);
        assert_eq!(only("types::BSS region;", Highlight::Builtin), ["BSS"]);
        assert_eq!(only("struct types::Point p;", Highlight::Builtin), ["Point"]);
        assert_eq!(only("types::BSS_INIT;", Highlight::Constant), ["BSS_INIT"]);
        assert_eq!(only("use(abi::limit);", Highlight::Variable), ["limit"]);
        // One of each, in a declaration and in a call.
        assert_eq!(
            kinds("types::BSS region = types::BSS_INIT;"),
            [
                ("types", Highlight::Namespace),
                ("BSS", Highlight::Builtin),
                ("types", Highlight::Namespace),
                ("BSS_INIT", Highlight::Constant),
            ]
        );
        // Blanks around `::` do not matter.
        assert_eq!(only("abi :: memcpy(x);", Highlight::Function), ["memcpy"]);
        // A qualified name is not a module path: the dots rule stays separate.
        assert_eq!(only("module a.b;\ntypes::BSS c;", Highlight::Builtin), ["BSS"]);
        // A cast and `sizeof` have no name after them; naming conventions carry them.
        assert_eq!(only("x = (types::uint64_t)y;", Highlight::Builtin), ["uint64_t"]);
        assert_eq!(only("int n = sizeof source::Location;", Highlight::Builtin), ["int", "Location"]);
        assert_eq!(only("if (v == types::I32) {}", Highlight::Constant), ["I32"]);
    }

    #[test]
    fn braces_in_strings_and_comments_do_not_fold() {
        let text = "void f(void) {\n  char* s = \"{\";\n  // }\n  g();\n}\n";
        let folds = Ccx.folding("ccx", text);
        assert_eq!(folds.len(), 1);
        assert_eq!((folds[0].start_line, folds[0].end_line), (0, 4));
    }
}

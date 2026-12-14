//! A tokenizer and a declaration-level parser for CCX module source.
//!
//! The token rules are the compiler's own: `src/parse.ccx`'s `next()` in the mode
//! a module is read in. `build.ccx` enters that mode through `c_parser_init`, so
//! `//` and `/* */` are comments, `#` is a token (it introduces `#attr` and
//! `#config`), `::` is one token and `.` is not part of an identifier. The
//! constructs are the ones `LANGUAGE.md` describes, and an `impl` takes the shape
//! `src/c.ccx`'s `impl_header` and `impl_block` accept.
//!
//! Only file-scope structure is parsed: which name is declared where, and which
//! methods belong to which structure — from an `impl` block or from a `Tag::name`
//! definition, the compatible form the same section of the reference describes.
//! Bodies are skipped by matching braces, because navigation asks nothing that
//! needs statements or expressions and parsing them would spend the host's 50 ms
//! budget to answer nothing.
//!
//! # What it costs
//!
//! Measured over the 203 `.ccx` files in `vm-build` (203 files, 517k tokens, and
//! `c.ccx` at 289 KB the largest): 10 ms for the lot in release, the slowest file
//! 1.3 ms, 46 ms for the lot in a debug build. A single edit-path call parses the
//! caret's file and at most one more, so the numbers that matter are the per-file
//! ones.
//!
//! # What it does not do
//!
//! It does not build a type system, so it cannot say whether two same-named
//! declarations are the same entity; a name is matched as text within one file.
//!
//! The `#[ignore]`d check over the corpus asserts only what the source itself
//! answers, so a fixture written to agree with the parser cannot satisfy it: every
//! `module X;` is recognised, every `impl T {` line has an `Impl` of that type,
//! every `T::m(` definition is a method of `T`, and every span points at exactly
//! the name it claims. Run it with `CCX_CORPUS=<checkout> cargo test corpus --
//! --ignored`.

/// What a token is. `Literal` covers both string and character literals; the
/// parser never looks inside one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Ident,
    Number,
    Literal,
    Punct,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

/// One name this file declares.
#[derive(Clone, Debug)]
pub(crate) struct Decl {
    pub name: String,
    pub start: usize,
    pub end: usize,
    /// The spelling that opens a body: `struct Foo {` over `struct Foo;`, and a
    /// definition over its prototype. The host lists every location of a name,
    /// so two would turn each jump into a question.
    pub has_body: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Method {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// One field of a structure.
#[derive(Clone, Debug)]
pub(crate) struct Field {
    pub name: String,
    pub start: usize,
    pub end: usize,
}

/// A structure this file defines.
#[derive(Clone, Debug)]
pub(crate) struct Struct {
    pub name: String,
    pub fields: Vec<Field>,
}

/// `impl Counter { … }` — the methods a block adds to one structure.
#[derive(Clone, Debug)]
pub(crate) struct Impl {
    pub ty: String,
    pub methods: Vec<Method>,
    /// The block's byte span, so a caret inside one knows what `self` is.
    pub start: usize,
    pub end: usize,
}

/// One variable or parameter and the structure it holds.
#[derive(Clone, Debug)]
pub(crate) struct Variable {
    pub name: String,
    pub ty: String,
    /// Byte offset of the name being declared.
    pub at: usize,
    /// The span of the block the declaration sits in — its innermost `{ … }`, or
    /// the whole file for a file-scope object. A name declared inside one block
    /// does not shadow one declared in a sibling block.
    pub scope: (usize, usize),
}

#[derive(Default, Debug)]
pub(crate) struct File {
    pub tokens: Vec<Token>,
    pub declarations: Vec<Decl>,
    pub impls: Vec<Impl>,
    pub structs: Vec<Struct>,
    /// `Type *name` / `Type name` — a variable and the structure it holds. Only
    /// structures this file defines survive `parse`; anything else could not be
    /// reached without reading another file.
    pub variables: Vec<Variable>,
}

impl File {
    /// The structure `name` is declared as, following fields where needed.
    pub(crate) fn struct_named(&self, name: &str) -> Option<&Struct> {
        self.structs.iter().find(|structure| structure.name == name)
    }

    /// The structure the variable `name` holds at `offset`: the nearest
    /// declaration at or before the cursor whose block still covers it.
    ///
    /// Nearest declaration rather than the last in the table: a name can be
    /// declared again in a later function (`A *p` then `B *p`) or in a nested
    /// block, and the caret belongs to the one in scope there.
    pub(crate) fn type_of(&self, name: &str, offset: usize) -> Option<&str> {
        self.variables
            .iter()
            .filter(|variable| {
                variable.name == name
                    && variable.at <= offset
                    && variable.scope.0 <= offset
                    && offset < variable.scope.1
            })
            .max_by_key(|variable| variable.at)
            .map(|variable| variable.ty.as_str())
    }

    /// The structure whose `impl` block covers `offset`, for `self` inside a
    /// method body.
    pub(crate) fn impl_at(&self, offset: usize) -> Option<&Impl> {
        self.impls.iter().find(|block| block.start <= offset && offset < block.end)
    }
}

/// The tokens of `text`, with comments and literals kept out of the way.
pub(crate) fn lex(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // `//` to the end of the line, and a `/* … */` that does not nest.
        if byte == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if byte == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != byte {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            tokens.push(Token { kind: Kind::Literal, start, end: i });
            continue;
        }
        let start = i;
        if byte.is_ascii_alphabetic() || byte == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Token { kind: Kind::Ident, start, end: i });
            continue;
        }
        if byte.is_ascii_digit() {
            // A suffix (`UL`) belongs to the number.
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Token { kind: Kind::Number, start, end: i });
            continue;
        }
        // The multi-character operators `next()` combines, `<<=` and `>>=` included.
        let second = bytes.get(i + 1).copied();
        let third = bytes.get(i + 2).copied();
        let combined = matches!(
            (byte, second),
            (b':', Some(b':'))
                | (b'-', Some(b'>'))
                | (b'<', Some(b'<'))
                | (b'>', Some(b'>'))
                | (b'=', Some(b'='))
                | (b'!', Some(b'='))
                | (b'<', Some(b'='))
                | (b'>', Some(b'='))
                | (b'+', Some(b'='))
                | (b'-', Some(b'='))
                | (b'*', Some(b'='))
                | (b'/', Some(b'='))
                | (b'%', Some(b'='))
                | (b'&', Some(b'&'))
                | (b'&', Some(b'='))
                | (b'^', Some(b'='))
                | (b'|', Some(b'|'))
                | (b'|', Some(b'='))
                | (b'+', Some(b'+'))
                | (b'-', Some(b'-'))
        );
        if combined {
            let shift_assign =
                matches!((byte, second, third), (b'<', Some(b'<'), Some(b'=')) | (b'>', Some(b'>'), Some(b'=')));
            i += if shift_assign { 3 } else { 2 };
        } else {
            i += 1;
        }
        tokens.push(Token { kind: Kind::Punct, start, end: i });
    }
    tokens
}

/// The token holding `offset`, or the one it sits just after.
///
/// A caret at the end of a word still belongs to it — that is where the editor
/// leaves it after a double click on the right edge — so a token ending at the
/// offset wins over one starting there.
pub(crate) fn token_at(tokens: &[Token], offset: usize) -> Option<usize> {
    // The index of the first token starting at or after `offset`.
    let starts = tokens.partition_point(|token| token.start < offset);
    let before = starts.checked_sub(1);
    let ends_here = before.filter(|index| tokens[*index].end == offset);
    let starts_here = tokens.get(starts).filter(|token| token.start == offset).map(|_| starts);
    // At a boundary the word wins: `types|::` is `types`, and `::|add` is `add`.
    if let Some(index) = [ends_here, starts_here].into_iter().flatten().find(|index| tokens[*index].kind == Kind::Ident)
    {
        return Some(index);
    }
    // Inside a token: the middle of a long identifier, or of `::`.
    if let Some(index) = before
        && offset < tokens[index].end
    {
        return Some(index);
    }
    ends_here.or(starts_here)
}

/// The file's declarations and `impl` blocks.
pub(crate) fn parse(text: &str) -> File {
    let tokens = lex(text);
    let closes = brace_closes(&tokens, text);
    let mut parser = Parser { text, tokens, i: 0, closes };
    let mut file = File::default();
    parser.file(&mut file);
    file.tokens = parser.tokens;
    locals(&mut file, text);
    // A typedef or a builtin has no members to reach. A structure this file
    // defines and a qualified `alias::Name` are both worth keeping.
    let known: Vec<String> = file.structs.iter().map(|structure| structure.name.clone()).collect();
    file.variables.retain(|variable| variable.ty.contains("::") || known.contains(&variable.ty));
    file
}

/// Record every `Name *var` / `struct Name *var` whose `Name` is a structure this
/// file defines, wherever it sits — a parameter, a file-scope object, or a local
/// inside a body (which the parser skips, so this reads the tokens directly).
///
/// The known-structure requirement is the safety: in `a * b` the `a` would have to
/// name a structure for this to record anything, and a structure name is not what
/// an operand of `*` usually is.
fn locals(file: &mut File, text: &str) {
    let known: Vec<String> = file.structs.iter().map(|structure| structure.name.clone()).collect();
    // No early return when `known` is empty: a qualified type (`heap::Table table`)
    // is kept by `parse` regardless, and the bare name is filtered against `known`
    // below, so a file without its own structures still records those variables.
    // A structure's field declaration spells out exactly like a local
    // (`struct Node *next;`), so those positions must be skipped: recording one as
    // a variable would answer `x->next->y` through a field that is not a variable.
    let field_names: Vec<usize> =
        file.structs.iter().flat_map(|structure| structure.fields.iter().map(|field| field.start)).collect();
    let word = |at: usize| -> &str {
        match file.tokens.get(at) {
            Some(token) => &text[token.start..token.end],
            None => "",
        }
    };
    let is_ident = |at: usize| file.tokens.get(at).is_some_and(|token| token.kind == Kind::Ident);
    // Where each `{` closes, so a declaration carries the span of the block it
    // sits in and `type_of` can tell a shadow from a sibling's name.
    let closes = brace_closes(&file.tokens, text);
    let mut open: Vec<usize> = Vec::new();
    // Declarations inside `( … )` are parameters: `params` records them with the
    // enclosing body's span, and a prototype's names must not outlive it.
    let mut paren = 0usize;
    for at in 0..file.tokens.len() {
        if word(at) == "(" {
            paren += 1;
            continue;
        }
        if word(at) == ")" {
            paren = paren.saturating_sub(1);
            continue;
        }
        if word(at) == "{" {
            open.push(at);
            continue;
        }
        if word(at) == "}" {
            open.pop();
            continue;
        }
        if paren > 0 {
            continue;
        }
        // `struct Name`, `struct alias::Name`, or a bare `Name` / `alias::Name`,
        // then an optional `*`, then the name.
        let (tag_at, mut name_at) = if word(at) == "struct" && is_ident(at + 1) {
            (at + 1, at + 2)
        } else if is_ident(at) {
            (at, at + 1)
        } else {
            continue;
        };
        let tag = if word(name_at) == "::" && is_ident(name_at + 1) {
            let qualified = format!("{}::{}", word(tag_at), word(name_at + 1));
            name_at += 2;
            qualified
        } else {
            let tag = word(tag_at).to_owned();
            if !known.iter().any(|structure| structure == &tag) {
                continue;
            }
            tag
        };
        if word(name_at) == "*" {
            name_at += 1;
        }
        if !is_ident(name_at) || is_type_word(word(name_at)) {
            continue;
        }
        // The declarator has to end here: `Name *var` inside an expression is a
        // multiplication, and its "name" would be followed by an operator.
        if !matches!(word(name_at + 1), "=" | ";" | "," | ")" | "[") {
            continue;
        }
        if field_names.contains(&file.tokens[name_at].start) {
            continue;
        }
        let scope = match open.last() {
            Some(&brace) => {
                let close = closes.get(brace).copied().unwrap_or(usize::MAX);
                let end = file.tokens.get(close).map_or(text.len(), |token| token.end);
                (file.tokens[brace].start, end)
            }
            None => (0, text.len()),
        };
        let name = word(name_at).to_owned();
        let at = file.tokens[name_at].start;
        // A second declaration of the same name is a shadow, not a duplicate: the
        // cursor picks between them.
        file.variables.push(Variable { name, ty: tag, at, scope });
    }
}

/// The index of the token closing each `{`, by the `{`'s own token index;
/// `usize::MAX` when a brace is never closed.
fn brace_closes(tokens: &[Token], text: &str) -> Vec<usize> {
    let mut closes = vec![usize::MAX; tokens.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        match &text[token.start..token.end] {
            "{" => stack.push(at),
            "}" => {
                if let Some(open) = stack.pop() {
                    closes[open] = at;
                }
            }
            _ => {}
        }
    }
    closes
}

struct Parser<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    i: usize,
    /// The token index closing each `{`, by the brace's own index.
    closes: Vec<usize>,
}

impl<'a> Parser<'a> {
    fn word(&self, at: usize) -> &'a str {
        match self.tokens.get(at) {
            Some(token) => &self.text[token.start..token.end],
            None => "",
        }
    }

    fn at(&self, offset: usize) -> &'a str {
        self.word(self.i + offset)
    }

    fn kind(&self, offset: usize) -> Option<Kind> {
        self.tokens.get(self.i + offset).map(|token| token.kind)
    }

    fn is_ident(&self, offset: usize) -> bool {
        self.kind(offset) == Some(Kind::Ident)
    }

    fn bump(&mut self) {
        self.i += 1;
    }

    fn eat(&mut self, word: &str) -> bool {
        if self.at(0) == word {
            self.bump();
            return true;
        }
        false
    }

    fn file(&mut self, file: &mut File) {
        while self.i < self.tokens.len() {
            let before = self.i;
            self.file_item(file);
            // Every item must consume at least one token. A path that forgot to
            // would spin here until the host's CPU budget killed the plugin, so the
            // cursor is forced forward instead.
            if self.i == before {
                self.bump();
            }
        }
    }

    /// One file-scope item: a declaration, a record, an `impl`, or a directive.
    fn file_item(&mut self, file: &mut File) {
        if self.eat(";") || self.eat("export") {
            return;
        }
        if self.at(0) == "#" {
            self.skip_attribute();
            return;
        }
        match self.at(0) {
            "impl" => {
                if let Some(block) = self.impl_block(file) {
                    file.impls.push(block);
                }
            }
            "struct" | "union" => self.record(file, false),
            "enum" => self.record(file, true),
            "typedef" => self.typedef_name(file),
            "module" | "import" | "target" | "static_assert" => self.skip_statement(),
            _ => self.declarator(file),
        }
    }

    /// Past `#ident` and its optional `[…]` group.
    fn skip_attribute(&mut self) {
        self.bump();
        if self.is_ident(0) {
            self.bump();
        }
        if self.at(0) == "[" {
            self.skip_group("[", "]");
        }
    }

    /// Past a `{ … }`, `[ … ]` or `( … )` group starting at the current token.
    fn skip_group(&mut self, open: &str, close: &str) {
        if self.at(0) != open {
            return;
        }
        let mut depth = 0usize;
        while self.i < self.tokens.len() {
            let word = self.at(0);
            if word == open {
                depth += 1;
            } else if word == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    self.bump();
                    return;
                }
            }
            self.bump();
        }
    }

    /// Past `module …;`, `import …;` and the like.
    fn skip_statement(&mut self) {
        while self.i < self.tokens.len() {
            match self.at(0) {
                ";" => {
                    self.bump();
                    return;
                }
                "{" | "[" | "(" => {
                    let (open, close) = match self.at(0) {
                        "{" => ("{", "}"),
                        "[" => ("[", "]"),
                        _ => ("(", ")"),
                    };
                    self.skip_group(open, close);
                }
                _ => self.bump(),
            }
        }
    }

    /// `impl Ident { method … }`.
    fn impl_block(&mut self, file: &mut File) -> Option<Impl> {
        self.bump();
        if !self.is_ident(0) {
            self.skip_statement();
            return None;
        }
        let ty = self.word(self.i).to_owned();
        self.bump();
        if self.at(0) != "{" {
            self.skip_statement();
            return None;
        }
        let open = self.tokens[self.i].start;
        self.bump();
        let mut methods = Vec::new();
        while self.i < self.tokens.len() && self.at(0) != "}" {
            if self.eat(";") {
                continue;
            }
            if self.at(0) == "#" {
                self.skip_attribute();
                continue;
            }
            match self.method(file) {
                Some(method) => methods.push(method),
                // Nothing recognizable: step over the token so the loop ends.
                None => self.bump(),
            }
        }
        let close = self.tokens.get(self.i).map_or(self.text.len(), |token| token.start);
        self.eat("}");
        Some(Impl { ty, methods, start: open, end: close })
    }

    /// `function-signature [ const ] compound-statement` inside an `impl`.
    fn method(&mut self, file: &mut File) -> Option<Method> {
        while self.i < self.tokens.len() {
            match self.at(0) {
                "(" => break,
                "{" | "}" | ";" => {
                    self.eat(";");
                    return None;
                }
                _ => self.bump(),
            }
        }
        if self.at(0) != "(" {
            return None;
        }
        // The name is the identifier before the parameter list, or the one inside
        // a function-pointer return type: `void (*f)(int)`.
        let name = if self.at(1) == "*" && self.is_ident(2) {
            let token = self.tokens[self.i + 2];
            Some((self.word(self.i + 2).to_owned(), token.start, token.end))
        } else {
            self.i
                .checked_sub(1)
                .filter(|at| self.tokens[*at].kind == Kind::Ident && !is_type_word(self.word(*at)))
                .map(|at| (self.word(at).to_owned(), self.tokens[at].start, self.tokens[at].end))
        };
        // The parameter list is recorded through `params`, which gives each name
        // the span of the body that follows it.
        self.params(file);
        // A trailing `const` marks a read-only receiver, then the body.
        self.eat("const");
        if self.at(0) == "{" {
            self.skip_group("{", "}");
        } else {
            self.eat(";");
        }
        name.map(|(name, start, end)| Method { name, start, end })
    }

    /// One field declaration `segment..end`, as `(name, name span, type)`.
    ///
    /// A member with a parameter list is a method declaration, not a field, and
    /// answers `None`. A bracketed extent (`int slots[MAX]`) is skipped so the
    /// extent's identifier is not mistaken for the name.
    fn field(&self, from: usize, to: usize) -> Option<Field> {
        let mut name = None;
        let mut bracket = 0usize;
        let mut brace = 0usize;
        for at in from..to {
            match self.word(at) {
                "(" => return None,
                "[" => bracket += 1,
                "]" => bracket = bracket.saturating_sub(1),
                "{" => brace += 1,
                "}" => brace = brace.saturating_sub(1),
                word => {
                    // Only the declarator's own level names the field: an identifier
                    // inside a nested aggregate body is that body's field, not this
                    // declaration's name.
                    if bracket == 0 && brace == 0 && self.tokens[at].kind == Kind::Ident && !is_type_word(word) {
                        let token = self.tokens[at];
                        name = Some((word.to_owned(), token.start, token.end));
                    }
                }
            }
        }
        let (name, start, end) = name?;
        Some(Field { name, start, end })
    }

    /// Every field a declaration `from..to` introduces: `int x, y;` is two.
    ///
    /// Only a comma at the declaration's own level separates names — one inside
    /// `[ … ]` (an array extent) or `( … )` (a parameter list) belongs to that
    /// part.
    fn fields(&self, from: usize, to: usize) -> Vec<Field> {
        let mut out = Vec::new();
        let mut depth = 0usize;
        let mut segment = from;
        for at in from..to {
            match self.word(at) {
                // A nested aggregate's commas belong to the inner declaration:
                // `struct { int a, b; } pair;` is one field, `pair`.
                "[" | "(" | "{" => depth += 1,
                "]" | ")" | "}" => depth = depth.saturating_sub(1),
                "," if depth == 0 => {
                    if let Some(field) = self.field(segment, at) {
                        out.push(field);
                    }
                    segment = at + 1;
                }
                _ => {}
            }
        }
        if let Some(field) = self.field(segment, to) {
            out.push(field);
        }
        out
    }

    /// The type of the declarator `from..to`: `types::Operation` for a qualified
    /// name, the name alone for one this file may define. `None` for a builtin or
    /// a typedef, which has no members to reach.
    ///
    /// Builtins and qualifiers are stepped over (`int`, `const`, `unsigned long`),
    /// and the managed prefixes too (`heap Node *n`).
    fn type_name(&self, from: usize, to: usize) -> Option<String> {
        let mut bracket = 0usize;
        for at in from..to {
            match self.word(at) {
                "[" => bracket += 1,
                "]" => bracket = bracket.saturating_sub(1),
                word => {
                    if bracket != 0 || self.tokens[at].kind != Kind::Ident || is_type_word(word) {
                        continue;
                    }
                    // `alias::Name` — the structure is declared in the module the
                    // alias names, which `navigation` resolves through the import.
                    if self.word(at + 1) == "::" && self.tokens.get(at + 2).is_some_and(|t| t.kind == Kind::Ident) {
                        return Some(format!("{word}::{}", self.word(at + 2)));
                    }
                    if is_type_prefix(word) || self.word(at + 1) == "::" {
                        continue;
                    }
                    return Some(word.to_owned());
                }
            }
        }
        None
    }

    /// A parameter list at `(`, its `struct P *p` parameters recorded as
    /// `p -> P`.
    fn params(&mut self, file: &mut File) {
        if self.at(0) != "(" {
            return;
        }
        self.bump();
        let mut depth = 1usize;
        let mut segment = self.i;
        let mut segments: Vec<(usize, usize)> = Vec::new();
        while self.i < self.tokens.len() && depth > 0 {
            match self.at(0) {
                "(" => depth += 1,
                ")" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                "," if depth == 1 => {
                    segments.push((segment, self.i));
                    segment = self.i + 1;
                }
                _ => {}
            }
            self.bump();
        }
        if depth == 0 {
            segments.push((segment, self.i));
        }
        self.eat(")");
        // A parameter lives as long as the function's body, which starts after the
        // list (past an optional trailing `const`). A prototype has no body, and
        // its names must not outlive it into the rest of the file.
        let mut body = self.i;
        if self.word(body) == "const" {
            body += 1;
        }
        if self.word(body) != "{" {
            return;
        }
        let close = self.closes.get(body).copied().unwrap_or(usize::MAX);
        let end = self.tokens.get(close).map_or(self.text.len(), |token| token.end);
        let scope = (self.tokens[body].start, end);
        for (from, to) in segments {
            self.variable(file, from, to, scope);
        }
    }

    /// Record `name -> type` for one declarator, when it holds a structure.
    fn variable(&self, file: &mut File, from: usize, to: usize, scope: (usize, usize)) {
        let mut name = None;
        let mut bracket = 0usize;
        for at in from..to {
            match self.word(at) {
                "[" => bracket += 1,
                "]" => bracket = bracket.saturating_sub(1),
                word => {
                    if bracket == 0 && self.tokens[at].kind == Kind::Ident && !is_type_word(word) {
                        name = Some((word.to_owned(), at));
                    }
                }
            }
        }
        let Some((name, at)) = name else {
            return;
        };
        if let Some(ty) = self.type_name(from, at) {
            file.variables.push(Variable { name, ty, at: self.tokens[at].start, scope });
        }
    }

    /// A `struct`/`union`/`enum`: its tag, its body, and an enum's constants.
    fn record(&mut self, file: &mut File, constants: bool) {
        let start = self.i;
        self.bump();
        let tag = if self.is_ident(0) {
            let token = self.tokens[self.i];
            self.bump();
            Some((self.word(self.i - 1).to_owned(), token.start, token.end))
        } else {
            None
        };
        if self.at(0) != "{" {
            // `struct Foo;` — a forward declaration that names the tag without
            // defining it.
            if self.at(0) == ";" {
                if let Some((name, start, end)) = tag {
                    file.declare(&name, start, end, false);
                }
                self.bump();
                return;
            }
            // Anything else is not a structure definition: a variable or a function
            // returning the tag (`struct Box create_box(…)`, `struct Box *next(…)`).
            // `declarator` skips a function body whole; `skip_statement` would run
            // past it (a definition has no trailing `;`) and swallow what follows.
            self.i = start;
            self.declarator(file);
            return;
        }
        let tag_name = tag.as_ref().map(|(name, ..)| name.clone());
        if let Some((name, start, end)) = tag {
            file.declare(&name, start, end, true);
        }
        let open = self.tokens[self.i].start;
        self.bump();
        let mut depth = 1usize;
        let mut item_start = true;
        let mut segment = self.i;
        let mut fields: Vec<Field> = Vec::new();
        while self.i < self.tokens.len() && depth > 0 {
            let word = self.at(0);
            if word == "{" {
                depth += 1;
                item_start = false;
            } else if word == "}" {
                depth -= 1;
                if depth == 0 {
                    self.bump();
                    break;
                }
            } else if !constants && depth == 1 && word == ";" {
                // A field declaration runs from the previous `;` to this one, and
                // may name several fields: `int x, y;`.
                fields.extend(self.fields(segment, self.i));
                segment = self.i + 1;
            } else if constants && depth == 1 && word == "," {
                item_start = true;
            } else if constants && depth == 1 && item_start && self.tokens[self.i].kind == Kind::Ident {
                let token = self.tokens[self.i];
                file.declare(self.word(self.i), token.start, token.end, false);
                item_start = false;
            }
            self.bump();
        }
        if !fields.is_empty()
            && let Some(name) = tag_name
        {
            file.structs.push(Struct { name, fields });
        }
        let _ = open;
        self.eat(";");
    }

    /// `typedef … Name;` — the name is the last identifier before the `;`, or
    /// the one after `*` inside `(*Name)`.
    ///
    /// A typedef of an anonymous aggregate is how this language writes most of its
    /// structures (`typedef struct { … } Operation;`), so the body's fields are
    /// recorded under the typedef's name: `op->kind` for `types::Operation op`
    /// needs them.
    fn typedef_name(&mut self, file: &mut File) {
        self.bump();
        let mut depth = 0usize;
        let mut last = None;
        let mut body: Option<(usize, usize)> = None;
        while self.i < self.tokens.len() {
            let word = self.at(0);
            match word {
                ";" if depth == 0 => {
                    self.bump();
                    break;
                }
                "(" => {
                    if self.at(1) == "*" && self.is_ident(2) {
                        let token = self.tokens[self.i + 2];
                        last = Some((self.word(self.i + 2).to_owned(), token.start, token.end));
                        self.i += 3;
                        continue;
                    }
                    depth += 1;
                }
                "{" => {
                    if depth == 0 && body.is_none() {
                        body = Some((self.i, 0));
                    }
                    depth += 1;
                }
                "}" => {
                    if depth == 1
                        && let Some((open, 0)) = body
                    {
                        body = Some((open, self.i));
                    }
                    depth = depth.saturating_sub(1);
                }
                "[" => depth += 1,
                "]" | ")" => depth = depth.saturating_sub(1),
                _ => {
                    if depth == 0 && self.tokens[self.i].kind == Kind::Ident {
                        let token = self.tokens[self.i];
                        last = Some((self.word(self.i).to_owned(), token.start, token.end));
                    }
                }
            }
            self.bump();
        }
        if let Some((name, start, end)) = last {
            if let Some((open, close)) = body
                && close > open
            {
                let fields = self.body_fields(open, close);
                if !fields.is_empty() {
                    file.structs.push(Struct { name: name.clone(), fields });
                }
            }
            file.declare(&name, start, end, true);
        }
    }

    /// The fields of the aggregate body between the `{` at `open` and its `}` at
    /// `close`, one per `;` at this level. Nested braces are skipped whole.
    fn body_fields(&self, open: usize, close: usize) -> Vec<Field> {
        let mut fields = Vec::new();
        let mut depth = 0usize;
        let mut segment = open + 1;
        for at in open + 1..close {
            match self.word(at) {
                "{" => depth += 1,
                "}" => depth = depth.saturating_sub(1),
                ";" if depth == 0 => {
                    fields.extend(self.fields(segment, at));
                    segment = at + 1;
                }
                _ => {}
            }
        }
        fields
    }

    /// A declaration that is not a type or a `typedef`: a function with a body,
    /// a prototype, or a variable. Only the function name is kept.
    fn declarator(&mut self, file: &mut File) {
        while self.i < self.tokens.len() {
            let word = self.at(0);
            match word {
                "{" => {
                    self.skip_group("{", "}");
                    return;
                }
                "}" => {
                    // A `}` at file scope is stray — a body was consumed past its
                    // end. Consume it: returning without advancing would leave the
                    // caller on the same token.
                    self.bump();
                    return;
                }
                ";" => {
                    self.bump();
                    return;
                }
                "=" => {
                    // A variable with an initialiser: the name came before this,
                    // and an initialiser may hold calls and braces.
                    self.skip_statement();
                    return;
                }
                "(" => {
                    // The name is the identifier just before the parameter list —
                    // unless a `*` follows the parenthesis, which makes it the
                    // declarator's own start (`int (*handler)(void)`).
                    if self.at(1) != "*"
                        && let Some(at) = self.i.checked_sub(1)
                        && self.tokens[at].kind == Kind::Ident
                        && !is_type_word(self.word(at))
                    {
                        let token = self.tokens[at];
                        let name = self.word(at).to_owned();
                        // `int Counter::add(void) const { … }` defines a method
                        // outside the structure — the form the language reference
                        // documents next to `impl`, and which `tests/language`
                        // uses.
                        let owner = (at >= 2 && self.word(at - 1) == "::" && self.tokens[at - 2].kind == Kind::Ident)
                            .then(|| self.word(at - 2).to_owned());
                        self.params(file);
                        // A trailing `const` marks a read-only receiver on a method.
                        self.eat("const");
                        let body = self.at(0) == "{";
                        if body {
                            self.skip_group("{", "}");
                        } else {
                            self.eat(";");
                        }
                        match owner {
                            Some(ty) => file.method(&ty, &name, token.start, token.end),
                            None => file.declare(&name, token.start, token.end, body),
                        }
                        return;
                    }
                    self.params(file);
                    continue;
                }
                _ => {}
            }
            self.bump();
        }
    }
}

impl File {
    /// Register a method on `ty`, from an `impl` block or from a `Tag::name`
    /// definition. The first spelling of a name wins: the language allows one
    /// signature per method name.
    fn method(&mut self, ty: &str, name: &str, start: usize, end: usize) {
        let index = match self.impls.iter().position(|block| block.ty == ty) {
            Some(index) => index,
            None => {
                self.impls.push(Impl { ty: ty.to_owned(), methods: Vec::new(), start: 0, end: 0 });
                self.impls.len() - 1
            }
        };
        let block = &mut self.impls[index];
        if !block.methods.iter().any(|method| method.name == name) {
            block.methods.push(Method { name: name.to_owned(), start, end });
        }
    }

    fn declare(&mut self, name: &str, start: usize, end: usize, has_body: bool) {
        match self.declarations.iter_mut().find(|decl| decl.name == name) {
            Some(existing) if has_body && !existing.has_body => {
                existing.start = start;
                existing.end = end;
                existing.has_body = true;
            }
            Some(_) => {}
            None => self.declarations.push(Decl { name: name.to_owned(), start, end, has_body }),
        }
    }
}

/// The managed-type prefixes: they precede an element type, so `heap Node *n`
/// names `Node`, not `heap`.
fn is_type_prefix(word: &str) -> bool {
    matches!(word, "heap" | "weak" | "span")
}

/// Whether `word` is a type of its own: a builtin, a tag keyword, or a qualifier.
/// Used to tell `int f(` (a declarator names `f`) from `int (` (the declarator
/// starts at the parenthesis).
fn is_type_word(word: &str) -> bool {
    matches!(
        word,
        "void"
            | "char"
            | "short"
            | "int"
            | "long"
            | "float"
            | "double"
            | "signed"
            | "unsigned"
            | "bool"
            | "_Bool"
            | "const"
            | "volatile"
            | "struct"
            | "union"
            | "enum"
            | "static"
            | "extern"
            | "inline"
            | "register"
    )
}

/// `import ccx.types as types;` → `types` → `ccx.types`. Without `as` the alias
/// is the path's last segment.
#[derive(Default)]
pub(crate) struct Aliases(Vec<(String, String)>);

impl Aliases {
    fn add(&mut self, alias: &str, path: &str) {
        self.0.push((alias.to_owned(), path.to_owned()));
    }

    /// The one module this file imports under `alias`, or `None` when it names
    /// more than one.
    ///
    /// A shared alias means the file picks its import per target triple, as
    /// `#config[…]` blocks do, and this plugin cannot see the triple. Either
    /// module is a plausible answer and only one is live, so answering neither is
    /// the honest result. Measured on `vm-build`: one file, 3 references.
    pub(crate) fn only(&self, alias: &str) -> Option<&str> {
        let mut targets = self.0.iter().filter(|(name, _)| name == alias).map(|(_, path)| path.as_str());
        let first = targets.next()?;
        targets.all(|other| other == first).then_some(first)
    }
}

pub(crate) fn import_aliases(tokens: &[Token], text: &str) -> Aliases {
    let mut aliases = Aliases::default();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].kind != Kind::Ident || &text[tokens[i].start..tokens[i].end] != "import" {
            i += 1;
            continue;
        }
        // The path: one identifier, then `.` and another, as in `ccx.types`.
        let mut name_end = i + 1;
        let mut path = match tokens.get(name_end) {
            Some(token) if token.kind == Kind::Ident => text[token.start..token.end].to_owned(),
            _ => {
                i += 1;
                continue;
            }
        };
        name_end += 1;
        while let (Some(dot), Some(segment)) = (tokens.get(name_end), tokens.get(name_end + 1))
            && &text[dot.start..dot.end] == "."
            && segment.kind == Kind::Ident
        {
            path.push('.');
            path.push_str(&text[segment.start..segment.end]);
            name_end += 2;
        }
        let mut alias = path.rsplit('.').next().unwrap_or(&path).to_owned();
        if let Some(word) = tokens.get(name_end)
            && &text[word.start..word.end] == "as"
            && let Some(named) = tokens.get(name_end + 1)
            && named.kind == Kind::Ident
        {
            alias = text[named.start..named.end].to_owned();
            name_end += 2;
        }
        aliases.add(&alias, &path);
        i = name_end;
    }
    aliases
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        let mut found: Vec<String> = parse(text).declarations.into_iter().map(|decl| decl.name).collect();
        found.sort();
        found
    }

    #[test]
    fn comments_and_literals_are_not_tokens() {
        let tokens = lex("a // types::Foo\nb /* struct X {} */ \"struct Y\" c");
        let words: Vec<&str> =
            tokens.iter().map(|t| &"a // types::Foo\nb /* struct X {} */ \"struct Y\" c"[t.start..t.end]).collect();
        assert_eq!(words, ["a", "b", "\"struct Y\"", "c"]);
    }

    #[test]
    fn a_dotted_module_name_is_three_tokens() {
        // Module source mode: `.` does not join an identifier, unlike the target
        // description lexer.
        let text = "import ccx.types as types;";
        let tokens = lex(text);
        let words: Vec<&str> = tokens.iter().map(|t| &text[t.start..t.end]).collect();
        assert_eq!(words, ["import", "ccx", ".", "types", "as", "types", ";"]);
    }

    #[test]
    fn the_declaration_kinds_are_told_apart() {
        let text = "\
module ccx.a;
export struct Token {
    int n;
};
struct Forward;
typedef struct Token Token;
typedef void (*Drop)(void *value);
enum { max_i32 = 2147483647, other };
static int helper(int x) { return x; }
static int counter = 0;
int (*handler)(void);
int declared(void);
export int defined(int x)
{
    return helper(x);
}
";
        let mut found = names(text);
        found.sort();
        assert_eq!(found, ["Drop", "Forward", "Token", "declared", "defined", "helper", "max_i32", "other"]);
    }

    #[test]
    fn a_definition_wins_over_a_prototype_and_a_forward_declaration() {
        let file = parse("struct Slot;\nint f(int x);\nstruct Slot { int n; };\nint f(int x) { return x; }\n");
        let slot = file.declarations.iter().find(|decl| decl.name == "Slot").unwrap();
        assert!(slot.has_body);
        // The definition's `f`, not the prototype's.
        let f = file.declarations.iter().find(|decl| decl.name == "f").unwrap();
        assert!(f.has_body);
        let text = "struct Slot;\nint f(int x);\nstruct Slot { int n; };\nint f(int x) { return x; }\n";
        assert_eq!(&text[f.start..f.end], "f");
        assert!(f.start > text.find("int f(int x) {").unwrap());
    }

    #[test]
    fn an_impl_block_records_its_methods() {
        let text = "\
module ccx.counter;
impl Counter {
    int add(int n)
    {
        self->value += n;
        return self->value;
    }
    int get(void) const
    {
        return self->value;
    }
}
impl Counter {
    int reset(void)
    {
        return self->value;
    }
}
";
        let file = parse(text);
        assert_eq!(file.impls.len(), 2);
        let first: Vec<&str> = file.impls[0].methods.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(first, ["add", "get"]);
        let second: Vec<&str> = file.impls[1].methods.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(second, ["reset"]);
        assert_eq!(file.impls[0].ty, "Counter");
    }

    #[test]
    fn a_method_name_may_follow_a_pointer_return_type() {
        let text = "module m;\nimpl Box {\n    struct Slot *make(void)\n    {\n        return nullptr;\n    }\n}\n";
        let file = parse(text);
        assert_eq!(file.impls[0].methods[0].name, "make");
    }

    #[test]
    fn an_import_is_read_with_and_without_as() {
        let text = "module m;\nimport ccx.types as types;\nimport ccx.abi;\nimport app.util as u;\n";
        let tokens = lex(text);
        let aliases = import_aliases(&tokens, text);
        assert_eq!(aliases.only("types"), Some("ccx.types"));
        assert_eq!(aliases.only("abi"), Some("ccx.abi"));
        assert_eq!(aliases.only("u"), Some("app.util"));
        assert_eq!(aliases.only("b"), None);
    }

    #[test]
    fn the_same_alias_imported_twice_is_read_once_per_module() {
        let text = "module m;\nimport ccx.b as b;\nimport ccx.b as b;\nimport ccx.c as c;\nimport ccx.d as c;\n";
        let tokens = lex(text);
        let aliases = import_aliases(&tokens, text);
        assert_eq!(aliases.only("b"), Some("ccx.b"));
        assert_eq!(aliases.only("c"), None);
    }

    #[test]
    fn a_caret_at_the_end_of_a_word_belongs_to_it() {
        let text = "types::Foo x;";
        let tokens = lex(text);
        // `types` is 0..5; a caret at 5 (its right edge) still names it.
        assert_eq!(token_at(&tokens, 5), Some(0));
        assert_eq!(token_at(&tokens, 0), Some(0));
        // Inside a word, and inside a two-character operator.
        assert_eq!(token_at(&tokens, 2), Some(0));
        assert_eq!(token_at(&tokens, 6), Some(1));
    }

    /// Every `.ccx` under `$CCX_CORPUS`: properties with answers the source
    /// itself supplies, so a parser bug cannot satisfy them by accident.
    #[test]
    #[ignore]
    fn parses_the_whole_corpus() {
        let Ok(root) = std::env::var("CCX_CORPUS") else {
            return;
        };
        let mut files = Vec::new();
        collect(std::path::Path::new(&root), &mut files);
        files.sort();
        let mut modules = 0;
        let mut impls = 0;
        let mut methods = 0;
        let mut decls = 0;
        let mut tokens = 0;
        for path in &files {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            let file = parse(&text);
            tokens += file.tokens.len();
            // The stream tiles the file: in order, no overlap, at char bounds.
            for pair in file.tokens.windows(2) {
                assert!(pair[0].end <= pair[1].start, "{}: {:?} overlaps {:?}", path.display(), pair[0], pair[1]);
            }
            for token in &file.tokens {
                assert!(token.start < token.end, "{}: empty token {token:?}", path.display());
                assert!(
                    text.is_char_boundary(token.start) && text.is_char_boundary(token.end),
                    "{}: {token:?} splits a character",
                    path.display()
                );
            }
            // `module X;` at the head is what `declares_module` must agree with.
            let declared = text.lines().take(40).find_map(|line| {
                let line = line.trim();
                let named = line.strip_prefix("module ")?;
                let name = named.strip_suffix(';')?;
                Some(name.trim().to_owned())
            });
            if let Some(name) = &declared {
                modules += 1;
                assert!(declares_module_in(&text, name), "{}: module {name} not recognised", path.display());
            }
            // Every `impl T {` line in the source must have an `Impl` of that
            // type. A `Tag::name` definition adds one too, so the count is not
            // equal — the containment is what matters.
            for line in text.lines().filter(|line| line.starts_with("impl ")) {
                let ty = line.trim_start_matches("impl ").split_whitespace().next().unwrap_or("");
                assert!(file.impls.iter().any(|block| block.ty == ty), "{}: impl {ty} not registered", path.display());
            }
            // A method defined outside the structure, `int Counter::get(void)`,
            // must be attached to `Counter`.
            for (owner, name) in definitions_outside_structure(&text) {
                assert!(
                    file.impls
                        .iter()
                        .any(|block| block.ty == owner && block.methods.iter().any(|method| method.name == name)),
                    "{}: {owner}::{name} not registered",
                    path.display()
                );
            }
            impls += file.impls.len();
            for block in &file.impls {
                for method in &block.methods {
                    assert_eq!(
                        &text[method.start..method.end],
                        method.name.as_str(),
                        "{}: method span",
                        path.display()
                    );
                }
                methods += block.methods.len();
            }
            for decl in &file.declarations {
                assert_eq!(&text[decl.start..decl.end], decl.name.as_str(), "{}: decl span", path.display());
            }
            decls += file.declarations.len();
            // Member navigation: a field's span is its own name, and every recorded
            // variable holds a structure this file defines — anything else could not
            // be answered without reading another file.
            for structure in &file.structs {
                for field in &structure.fields {
                    assert_eq!(
                        &text[field.start..field.end],
                        field.name.as_str(),
                        "{}: field span in {}",
                        path.display(),
                        structure.name
                    );
                }
            }
            for variable in &file.variables {
                // A qualified type names its module, which the import resolves.
                if variable.ty.contains("::") {
                    continue;
                }
                assert!(
                    file.structs.iter().any(|structure| structure.name == variable.ty),
                    "{}: variable {} has unknown structure {}",
                    path.display(),
                    variable.name,
                    variable.ty
                );
            }
        }
        println!(
            "{} files, {tokens} tokens, {modules} modules, {impls} impl blocks, {methods} methods, {decls} declarations",
            files.len()
        );
    }

    /// The `Tag::name` pairs of method definitions written outside the structure:
    /// `int Counter::get(void)`. A call like `timing::now(...)` has no return type
    /// in front of the owner, which is what tells the two apart.
    fn definitions_outside_structure(text: &str) -> Vec<(String, String)> {
        let tokens = lex(text);
        let word = |at: usize| &text[tokens[at].start..tokens[at].end];
        let mut found = Vec::new();
        for i in 1..tokens.len().saturating_sub(3) {
            let qualified = tokens[i].kind == Kind::Ident
                && word(i + 1) == "::"
                && tokens[i + 2].kind == Kind::Ident
                && word(i + 3) == "(";
            let type_word = |at: usize| {
                tokens[at].kind == Kind::Ident && {
                    let word = word(at);
                    is_type_word(word) || word.starts_with(|c: char| c.is_ascii_uppercase()) || word.ends_with("_t")
                }
            };
            // `int Counter::get` — or `struct Slot *Counter::get`, where the star
            // needs a type word before it to be a return type rather than a
            // dereference of a call result.
            let returns = type_word(i - 1) || (word(i - 1) == "*" && i >= 2 && type_word(i - 2));
            if qualified && returns {
                found.push((word(i).to_owned(), word(i + 2).to_owned()));
            }
        }
        found
    }

    fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name != ".git" && name != "build" && name != "target" {
                    collect(&path, out);
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("ccx") {
                out.push(path);
            }
        }
    }

    /// The same test the navigation module runs, reachable from here.
    fn declares_module_in(text: &str, module: &str) -> bool {
        let head = &text[..text.len().min(4096)];
        let tokens = lex(head);
        let word = |at: usize| match tokens.get(at) {
            Some(token) => &head[token.start..token.end],
            None => "",
        };
        let ident = |at: usize| tokens.get(at).is_some_and(|token| token.kind == Kind::Ident);
        if word(0) != "module" || !ident(1) {
            return false;
        }
        let mut name = word(1).to_owned();
        let mut at = 2;
        while word(at) == "." && ident(at + 1) {
            name.push('.');
            name.push_str(word(at + 1));
            at += 2;
        }
        name == module && word(at) == ";"
    }

    #[test]
    fn a_stray_brace_does_not_hang_the_parser() {
        // A `}` at file scope used to leave the cursor where it was: `declarator`
        // returned without advancing, `file` called it again on the same token, and
        // the parser spun until the host's per-call CPU budget ran out — which the
        // IDE reports as a plugin crash, not as a missing answer.
        let text = "module m;\n}\nint f(void)\n{\n    return 0;\n}\n";
        let (sender, receiver) = std::sync::mpsc::channel();
        let owned = text.to_owned();
        std::thread::spawn(move || {
            let _ = sender.send(parse(&owned).declarations.len());
        });
        let declarations =
            receiver.recv_timeout(std::time::Duration::from_secs(5)).expect("the parser did not terminate");
        assert_eq!(declarations, 1, "`f` is the only declaration");
    }

    /// Every `.ccx` file under `$CCX_CORPUS`, parsed with a wall-clock limit: a
    /// parser that spins shows up as a timeout here rather than as the host killing
    /// the plugin mid-edit.
    #[test]
    #[ignore]
    fn every_ccx_file_parses_and_terminates() {
        let Ok(root) = std::env::var("CCX_CORPUS") else {
            return;
        };
        let mut files = Vec::new();
        collect(std::path::Path::new(&root), &mut files);
        files.sort();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut tokens = 0usize;
            for path in files {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let file = parse(&text);
                tokens += file.tokens.len();
            }
            let _ = sender.send(tokens);
        });
        let tokens = receiver
            .recv_timeout(std::time::Duration::from_secs(120))
            .expect("a file did not finish parsing within 120s");
        println!("{tokens} tokens over the corpus, no hang");
    }

    #[test]
    fn attributes_do_not_hide_the_declaration_behind_them() {
        let text = "module m;\n#attr[noreturn]\nexport void fail(const char *why);\n#config[target.os == \"linux\"]\nimport target.linux;\n";
        let mut found = names(text);
        found.sort();
        assert_eq!(found, ["fail"]);
    }
}

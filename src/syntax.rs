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

use std::collections::HashSet;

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

/// A file-scope function and the structure its return type names:
/// `struct Counter *next_counter(…)` → `next_counter` → `Counter`.
#[derive(Clone, Debug)]
pub(crate) struct Function {
    pub name: String,
    pub ty: String,
}

#[derive(Default, Debug)]
pub(crate) struct File {
    pub tokens: Vec<Token>,
    pub declarations: Vec<Decl>,
    pub impls: Vec<Impl>,
    pub structs: Vec<Struct>,
    /// `Type *name` / `Type name` — a variable and the structure it holds. Only
    /// structures the module defines, or a qualified type, survive `parse_unit`;
    /// anything else has no members to reach.
    pub variables: Vec<Variable>,
    /// `struct Counter *next_counter(…)` — a function and the structure its
    /// return type names, so `next_counter(…)->value` can be answered. Filtered
    /// like `variables` in `parse`.
    pub functions: Vec<Function>,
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

    /// The structure the file-scope object `name` holds: what the module's other
    /// files see of this one's variables.
    pub(crate) fn object(&self, name: &str) -> Option<&str> {
        self.variables
            .iter()
            .find(|variable| variable.name == name && variable.scope.0 == 0)
            .map(|variable| variable.ty.as_str())
    }

    /// The structure the function `name` returns.
    pub(crate) fn returns(&self, name: &str) -> Option<&str> {
        self.functions.iter().find(|function| function.name == name).map(|function| function.ty.as_str())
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
    parse_unit(&[text]).pop().unwrap_or_default()
}

/// The files of one module, each parsed on its own but knowing the structures of
/// all: a part declares `Counter *c` with the `Counter` of another part.
///
/// The first is the one the caret is in. The locals of the others are out of its
/// reach, so their bodies are not searched for any.
pub(crate) fn parse_unit(texts: &[&str]) -> Vec<File> {
    let mut files: Vec<File> = texts
        .iter()
        .map(|text| {
            let tokens = lex(text);
            let closes = brace_closes(&tokens, text);
            let mut parser = Parser { text, tokens, i: 0, closes };
            let mut file = File::default();
            parser.file(&mut file);
            file.tokens = parser.tokens;
            file
        })
        .collect();
    let known: HashSet<String> =
        files.iter().flat_map(|file| file.structs.iter().map(|structure| structure.name.clone())).collect();
    for (at, (file, text)) in files.iter_mut().zip(texts).enumerate() {
        locals(file, text, &known, at == 0);
        // A typedef or a builtin has no members to reach. A structure the module
        // defines and a qualified `alias::Name` are both worth keeping.
        file.variables.retain(|variable| variable.ty.contains("::") || known.contains(&variable.ty));
        file.functions.retain(|function| function.ty.contains("::") || known.contains(&function.ty));
    }
    files
}

/// Record every `Name *var` / `struct Name *var` whose `Name` is one of the module's
/// `known` structures, wherever it sits — a parameter, a file-scope object, or a local
/// inside a body (which the parser skips, so this reads the tokens directly).
///
/// The known-structure requirement is the safety: in `a * b` the `a` would have to
/// name a structure for this to record anything, and a structure name is not what
/// an operand of `*` usually is.
fn locals(file: &mut File, text: &str, known: &HashSet<String>, bodies: bool) {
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
    // Declarations inside a parameter list are `params`' business: it records
    // them with the enclosing body's span, and a prototype's names must not
    // outlive it. A `for ( … )` initialiser is not a parameter list though, so
    // the `(` after a control keyword opens a plain grouping.
    let mut paren = 0usize;
    let mut next = 0;
    while next < file.tokens.len() {
        let at = next;
        next += 1;
        if word(at) == "(" {
            let control =
                at.checked_sub(1).is_some_and(|before| matches!(word(before), "for" | "if" | "while" | "switch"));
            if !control {
                paren += 1;
            }
            continue;
        }
        if word(at) == ")" {
            paren = paren.saturating_sub(1);
            continue;
        }
        if word(at) == "{" {
            if !bodies {
                next = closes[at].saturating_add(1);
                continue;
            }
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
            let tag = word(tag_at);
            if !known.contains(tag) {
                continue;
            }
            tag.to_owned()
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
    ///
    /// The constants of `typedef enum { … } Type;` are declared as those of a plain
    /// `enum` are.
    fn typedef_name(&mut self, file: &mut File) {
        self.bump();
        let constants = self.at(0) == "enum";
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
                && constants
            {
                self.body_constants(file, open, close);
            } else if let Some((open, close)) = body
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

    /// Declare the constants of the enum body between the `{` at `open` and its `}`
    /// at `close`: the identifier that starts each item, not those in its value.
    fn body_constants(&self, file: &mut File, open: usize, close: usize) {
        let mut depth = 0usize;
        let mut item_start = true;
        for at in open + 1..close {
            match self.word(at) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                "," if depth == 0 => {
                    item_start = true;
                    continue;
                }
                word if item_start && self.tokens[at].kind == Kind::Ident => {
                    file.declare(word, self.tokens[at].start, self.tokens[at].end, false);
                }
                _ => {}
            }
            item_start = false;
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
        // The start of the declaration, for the return type of a function whose
        // name is found further along.
        let start = self.i;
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
                        // A function returning a structure this file may define:
                        // `struct Counter *next_counter(…)` records
                        // `next_counter -> Counter`. A method (`T::name`) is left
                        // to the `impl` record, where its owner is known.
                        if owner.is_none()
                            && let Some(ty) = self.type_name(start, at)
                        {
                            file.functions.push(Function { name: name.clone(), ty });
                        }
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

    pub(crate) fn has(&self, alias: &str) -> bool {
        self.0.iter().any(|(name, _)| name == alias)
    }

    pub(crate) fn extend(&mut self, other: Aliases) {
        self.0.extend(other.0);
    }

    /// Take from `other` the aliases this one does not bind itself.
    pub(crate) fn fill_from(&mut self, other: Aliases) {
        let missing: Vec<_> = other.0.into_iter().filter(|(name, _)| !self.has(name)).collect();
        self.0.extend(missing);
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

/// The dotted name starting at token `at`, as in `ccx.types`, and the index of
/// the token after it.
pub(crate) fn dotted_name(tokens: &[Token], text: &str, at: usize) -> Option<(String, usize)> {
    let first = tokens.get(at).filter(|token| token.kind == Kind::Ident)?;
    let mut name = text[first.start..first.end].to_owned();
    let mut end = at + 1;
    while let (Some(dot), Some(segment)) = (tokens.get(end), tokens.get(end + 1))
        && &text[dot.start..dot.end] == "."
        && segment.kind == Kind::Ident
    {
        name.push('.');
        name.push_str(&text[segment.start..segment.end]);
        end += 2;
    }
    Some((name, end))
}

pub(crate) fn import_aliases(tokens: &[Token], text: &str) -> Aliases {
    let mut aliases = Aliases::default();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].kind != Kind::Ident || &text[tokens[i].start..tokens[i].end] != "import" {
            i += 1;
            continue;
        }
        let Some((path, mut name_end)) = dotted_name(tokens, text, i + 1) else {
            i += 1;
            continue;
        };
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
#[path = "syntax_test.rs"]
mod tests;

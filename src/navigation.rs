//! Go to Declaration for CCX names.
//!
//! A `providers` `definition` callback, not a whole-tree indexer. The host calls
//! it from `lsp_goto` for one position and drops an answer later than ~50 ms, so
//! it parses nothing but the caret's own file and the one that answers. Finding
//! that file costs a glob and a read of each candidate's `module` line — usually
//! one or two, at most 16.
//!
//! Names are resolved on a token stream (`crate::syntax`), not by scanning bytes:
//! `types::Foo` is three tokens wherever it is written, and the methods of a
//! structure are parsed from its `impl` blocks. What the parser cannot see it does
//! not guess — an alias bound by two `#config[…]` imports (which pick one per
//! target triple) yields no answer rather than another platform's definition.
//!
//! The left half of `::` is read in one order: an import alias first, then a
//! structure this file defines methods for. Those cannot both be live — the
//! language refuses an `impl` for another module's structure (`c.ccx`: "impl
//! requires a structure owned by this module") — so the order costs nothing and no
//! project read is needed for the second case.
//!
//! A module may be several files: `module-part` lines in the build manifest append
//! them to the module's own (`crate::manifest`). They read as one, so what a file
//! does not answer itself - a bare name, an import alias (a part may not write
//! imports), a structure, a file-scope object - is looked up in the module's other
//! files. Those are read only when the caret's file has not settled the answer.
//!
//! A member (`.x`, `->x`) is answered from the receiver's type: `self` inside an
//! `impl` block, or a variable whose declaration names a structure of this module.
//! Fields and methods share one namespace, so both are looked up. A receiver whose
//! type is not here — a call's result, an array element, a chain through a field, a
//! qualified type — answers nothing rather than guessing.

use openidea_plugin::providers::{Document, Providers};
use openidea_plugin::text::position;
use openidea_plugin::{Location, Position, Range, host};

use crate::manifest;
use crate::syntax::{self, Aliases, Kind, Token};

use crate::Ccx;

impl Providers for Ccx {
    fn definition(&mut self, doc: &Document, at: Position) -> Vec<Location> {
        let text = &doc.text;
        let file = syntax::parse(text);
        let tokens = &file.tokens;
        let Some(offset) = openidea_plugin::text::offset(text, at) else {
            return Vec::new();
        };
        let Some(index) = syntax::token_at(tokens, offset) else {
            return Vec::new();
        };
        if tokens[index].kind != Kind::Ident {
            return Vec::new();
        }
        // Before a member: the dots of `import ccx.types;` are not field accesses.
        if let Some(module) = imported_at(tokens, text, index) {
            return module_files(&doc.path, &module);
        }
        // `p->x`, `p.x`, `self->x`: a member. The receiver's type decides which
        // structure to look in, so this needs no more than a declaration the file
        // already holds.
        if is_member_access(tokens, text, index) {
            return member(&Unit::around(doc), index);
        }
        let word = &text[tokens[index].start..tokens[index].end];
        let Some((left, right)) = qualified_at(tokens, text, index) else {
            return bare(&file, doc, word, tokens[index].start);
        };
        let own = syntax::import_aliases(tokens, text);
        // `Counter::new` — the left half names a structure this module defines, and
        // the method is one an `impl` block adds. The language allows no
        // `impl` for another module's structure (`c.ccx`: "impl requires a
        // structure owned by this module"), so no other module is read.
        if !own.has(&left) {
            let methods = methods(&file, &left, &right);
            if !methods.is_empty() {
                return methods.into_iter().map(|(from, to)| location(&doc.path, text, from, to)).collect();
            }
            let unit = Unit::around(doc);
            let aliases = unit.aliases();
            return match aliases.only(&left) {
                Some(module) => exported(&doc.path, module, |unit| unit.declaration(&right).into_iter().collect()),
                None if aliases.has(&left) => Vec::new(),
                None => unit.methods(&left, &right),
            };
        }
        // `alias::name` reaches another module when the alias is an import. A
        // shared alias names two modules under `#config`, so there is no single
        // answer and none is better than a wrong one.
        match own.only(&left) {
            Some(module) => exported(&doc.path, module, |unit| unit.declaration(&right).into_iter().collect()),
            None => Vec::new(),
        }
    }
}

/// The declaration of a bare `word` at `at`: this file's, or that of another file
/// of its module.
///
/// The module's files read as one, so a definition anywhere in them wins over a
/// prototype here, as it does within a file. Nothing on the declaration itself:
/// jumping to where the caret is would leave the reader nowhere to go.
fn bare(file: &syntax::File, doc: &Document, word: &str, at: usize) -> Vec<Location> {
    let here = file.declarations.iter().find(|decl| decl.name == word);
    let on_it = here.is_some_and(|decl| decl.start == at);
    if let Some(decl) = here.filter(|decl| decl.has_body) {
        return if on_it { Vec::new() } else { vec![location(&doc.path, &doc.text, decl.start, decl.end)] };
    }
    let found = Unit::around(doc).declaration(word);
    let itself = here.filter(|_| on_it).map(|decl| location(&doc.path, &doc.text, decl.start, decl.end));
    found.filter(|found| itself.as_ref() != Some(found)).into_iter().collect()
}

/// The files that are compiled as one module, parsed together.
struct Unit {
    paths: Vec<String>,
    texts: Vec<String>,
    files: Vec<syntax::File>,
}

impl Unit {
    fn new(sources: Vec<(String, String)>) -> Self {
        let (paths, texts): (Vec<_>, Vec<_>) = sources.into_iter().unzip();
        let files = syntax::parse_unit(&texts.iter().map(String::as_str).collect::<Vec<_>>());
        Unit { paths, texts, files }
    }

    /// The module `doc` belongs to, with `doc` first.
    ///
    /// Alone when no manifest registers the module: another file with the same
    /// `module` line may be its alternative for another platform. A file no
    /// manifest lists although its module is registered is a `test-source`,
    /// which sees the whole module.
    fn around(doc: &Document) -> Self {
        let mut sources = vec![(doc.path.clone(), doc.text.clone())];
        if let Some(module) = declared_module(&doc.text)
            && let Some(project) = host::project_of(&doc.path)
        {
            let mut listed = manifest::registered(&project, &module);
            if listed.iter().any(|files| files.contains(&doc.path)) {
                listed.retain(|files| files.contains(&doc.path));
            }
            // Manifests that build the module from different files disagree on what
            // this one sees; only what they share is certain.
            let mut listed = listed.into_iter();
            let mut shared = listed.next().unwrap_or_default();
            for other in listed {
                shared.retain(|path| other.contains(path));
            }
            shared.retain(|path| *path != doc.path);
            sources.extend(read_module(&project, shared, &module));
        }
        Unit::new(sources)
    }

    fn sources(&self) -> impl Iterator<Item = (&str, &str, &syntax::File)> {
        self.paths.iter().zip(&self.texts).zip(&self.files).map(|((path, text), file)| (path.as_str(), &**text, file))
    }

    /// The import aliases in force: the first file's own, and for a name it does
    /// not import, the rest of the module's.
    fn aliases(&self) -> Aliases {
        let mut aliases = syntax::import_aliases(&self.files[0].tokens, &self.texts[0]);
        let mut rest = Aliases::default();
        for (_, text, file) in self.sources().skip(1) {
            rest.extend(syntax::import_aliases(&file.tokens, text));
        }
        aliases.fill_from(rest);
        aliases
    }

    /// The declaration of `name`: the one with a body, else the first.
    fn declaration(&self, name: &str) -> Option<Location> {
        let mut first = None;
        for (path, text, file) in self.sources() {
            for decl in file.declarations.iter().filter(|decl| decl.name == name) {
                if decl.has_body {
                    return Some(location(path, text, decl.start, decl.end));
                }
                first.get_or_insert_with(|| location(path, text, decl.start, decl.end));
            }
        }
        first
    }

    fn methods(&self, ty: &str, name: &str) -> Vec<Location> {
        self.sources()
            .flat_map(|(path, text, file)| {
                methods(file, ty, name).into_iter().map(move |(from, to)| location(path, text, from, to))
            })
            .collect()
    }

    /// A field, then a method: the two share one namespace, so the order only
    /// picks which span to show for a name that would not compile twice.
    fn member(&self, ty: &str, name: &str) -> Vec<Location> {
        let field = self.sources().find_map(|(path, text, file)| {
            let field = file.struct_named(ty)?.fields.iter().find(|field| field.name == name)?;
            Some(location(path, text, field.start, field.end))
        });
        field.map_or_else(|| self.methods(ty, name), |field| vec![field])
    }
}

/// The spans of the methods called `name` that `file` adds to `ty`.
fn methods(file: &syntax::File, ty: &str, name: &str) -> Vec<(usize, usize)> {
    file.impls
        .iter()
        .filter(|block| block.ty == ty)
        .flat_map(|block| block.methods.iter())
        .filter(|method| method.name == name)
        .map(|method| (method.start, method.end))
        .collect()
}

/// The module named by the `import` statement whose path or alias is at `index`.
fn imported_at(tokens: &[Token], text: &str, index: usize) -> Option<String> {
    let word = |at: usize| &text[tokens[at].start..tokens[at].end];
    let import = (0..index)
        .rev()
        .take_while(|&at| tokens[at].kind == Kind::Ident || word(at) == ".")
        .find(|&at| word(at) == "import")?;
    let (module, end) = syntax::dotted_name(tokens, text, import + 1)?;
    // `end` is the `as`, when there is one, and the alias follows it.
    (index < end || index == end + 1 && word(end) == "as").then_some(module)
}

/// The file of `module`, at the name in its `module` line: the module's own file
/// rather than its parts, and one for each platform it has an alternative for.
fn module_files(document: &str, module: &str) -> Vec<Location> {
    let Some(project) = host::project_of(document) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for sources in module_units(&project, module) {
        if let Some((path, text)) = sources.first()
            && let Some((_, start, end)) = module_line(text)
        {
            let file = location(path, text, start, end);
            if !found.contains(&file) {
                found.push(file);
            }
        }
    }
    found
}

/// What `find` answers in each unit that is `module`, seen from `document`.
fn exported(document: &str, module: &str, find: impl Fn(&Unit) -> Vec<Location>) -> Vec<Location> {
    let Some(project) = host::project_of(document) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for sources in module_units(&project, module) {
        // Manifests that differ in one file still share the others.
        for location in find(&Unit::new(sources)) {
            if !found.contains(&location) {
                found.push(location);
            }
        }
    }
    found
}

/// The name of the function called by the parenthesised group that ends at
/// `close` (a `)` token), when that name is a plain identifier.
///
/// A call reached through a member (`a.f()`) or a chain (`f()->g()`) returns
/// `None`: only a file-scope function has its return type recorded.
fn called(tokens: &[Token], text: &str, close: usize) -> Option<String> {
    if &text[tokens[close].start..tokens[close].end] != ")" {
        return None;
    }
    let mut depth = 0usize;
    let mut at = close;
    loop {
        let word = &text[tokens[at].start..tokens[at].end];
        match word {
            ")" => depth += 1,
            "(" => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        if at == 0 {
            return None;
        }
        at -= 1;
    }
    // The callee is the identifier directly before the `(`, and only a bare
    // one: `a.f(…)` and `a::f(…)` name a member or another module's function,
    // whose return type this file does not record.
    let name = at.checked_sub(1)?;
    if tokens[name].kind != Kind::Ident {
        return None;
    }
    let qualified = name
        .checked_sub(1)
        .is_some_and(|before| matches!(&text[tokens[before].start..tokens[before].end], "." | "->" | "::"));
    if qualified {
        return None;
    }
    Some(text[tokens[name].start..tokens[name].end].to_owned())
}

/// Whether the identifier at `index` follows `.` or `->`.
fn is_member_access(tokens: &[Token], text: &str, index: usize) -> bool {
    match index.checked_sub(1).and_then(|at| tokens.get(at)) {
        Some(token) => matches!(&text[token.start..token.end], "." | "->"),
        None => false,
    }
}

/// The declaration of the member named at `index`, following the receiver's type.
///
/// Four ways to reach a member, and each needs the receiver's type:
/// `self->x` inside an `impl` block (the block names the structure), `p->x` /
/// `p.x` where `p` is a parameter or file-scope variable whose declaration names
/// a structure, `f(…)->x` where the call's callee is a file-scope function whose
/// return type names one, and a qualified type (`types::Operation`) reached
/// through its import. Any other receiver — an index, a chain, a parenthesised
/// expression — answers nothing, since a guess would send the reader somewhere
/// wrong.
fn member(unit: &Unit, index: usize) -> Vec<Location> {
    let (file, text) = (&unit.files[0], unit.texts[0].as_str());
    let tokens = &file.tokens;
    let name = &text[tokens[index].start..tokens[index].end];
    let Some(access) = index.checked_sub(1) else {
        return Vec::new();
    };
    let access_start = tokens[access].start;
    // The receiver is the token right before the `.`/`->`. Its index, not a
    // byte offset: `token_at` prefers the identifier at a boundary, which would
    // read `)` in `f(&m)->x` as `m`.
    let Some(receiver) = access.checked_sub(1) else {
        return Vec::new();
    };
    let holder = &text[tokens[receiver].start..tokens[receiver].end];
    let ty = if tokens[receiver].kind == Kind::Ident {
        // `self` inside a method body is the enclosing block's structure.
        // `self` inside an `impl` block takes the block's structure; in an out-of-line
        // `Counter::add(Counter *self, …)` body there is no block, but the parameter
        // list recorded the receiver's type as a variable.
        match holder {
            "self" => file
                .impl_at(access_start)
                .map(|block| block.ty.clone())
                .or_else(|| file.type_of("self", access_start).map(str::to_owned)),
            variable => file
                .type_of(variable, access_start)
                .or_else(|| unit.files[1..].iter().find_map(|other| other.object(variable)))
                .map(str::to_owned),
        }
    } else if holder == ")" {
        // `next_counter(&meter)->add(14)`: the call's result has the type the
        // callee returns, which the parser recorded for this module's functions.
        let called = called(tokens, text, receiver);
        match called {
            Some(callee) => unit.files.iter().find_map(|file| file.returns(&callee)).map(str::to_owned),
            None => None,
        }
    } else {
        None
    };
    let Some(ty) = ty else {
        return Vec::new();
    };
    // `alias::Name` names a structure in another module: the import says which.
    if let Some((alias, structure)) = ty.split_once("::") {
        return match unit.aliases().only(alias) {
            Some(module) => exported(&unit.paths[0], module, |unit| unit.member(structure, name)),
            None => Vec::new(),
        };
    }
    unit.member(&ty, name)
}

/// The halves of the qualified reference whose identifier is at `index`.
///
/// The caret may sit on either half — a reader expects both to answer — so this
/// returns the pair whichever side it is on. Two identifiers that merely sit next
/// to each other (`a b`) yield nothing.
fn qualified_at(tokens: &[Token], text: &str, index: usize) -> Option<(String, String)> {
    let word = |at: usize| -> Option<String> {
        let token = tokens.get(at)?;
        (token.kind == Kind::Ident).then(|| text[token.start..token.end].to_owned())
    };
    let is =
        |at: usize, want: &str| -> bool { tokens.get(at).is_some_and(|token| &text[token.start..token.end] == want) };
    // `word::rest`
    if is(index + 1, "::")
        && let Some(name) = word(index + 2)
    {
        return Some((word(index)?, name));
    }
    // `prefix::word`
    if is(index.wrapping_sub(1), "::")
        && let Some(alias) = word(index.wrapping_sub(2))
    {
        return Some((alias, word(index)?));
    }
    None
}

/// The files of `module`, one group for each way it is built, with their texts.
///
/// The manifest is the authority: a part is named after what it holds, not after
/// its module (`module ccx.build` in `src/build/cache.ccx`). A module no manifest
/// registers is looked for by its `module` line.
fn module_units(project: &host::Project, module: &str) -> Vec<Vec<(String, String)>> {
    let mut listed = manifest::registered(project, module);
    listed.dedup();
    let units: Vec<_> = listed
        .into_iter()
        .map(|paths| read_module(project, paths, module))
        .filter(|sources| !sources.is_empty())
        .collect();
    if !units.is_empty() {
        return units;
    }
    source_files(project, module).into_iter().map(|source| vec![source]).collect()
}

/// The texts of `paths`, without a file that is gone or, with a manifest out of
/// step, says it is another module.
fn read_module(project: &host::Project, paths: Vec<String>, module: &str) -> Vec<(String, String)> {
    paths
        .into_iter()
        .filter_map(|path| {
            let text = project.read_file(&path).ok()?;
            declares_module(&text, module).then_some((path, text))
        })
        .collect()
}

/// The `.ccx` files that declare `module`, each with the text that was read to
/// decide it.
///
/// The file's own `module` line is the answer; the glob only narrows the
/// candidates. It has to be a prefix glob (`**/args*.ccx`) rather than the exact
/// name, because a module's name and its file's name are not the same thing
/// here: `module runtime.args` lives in `runtime/args_api.ccx`, while the file
/// called `args.ccx` declares `runtime.args_impl`. The same glob keeps a
/// per-platform split whole — `heap_clear.ccx` and `heap_clear_darwin.ccx` both
/// say `module runtime.heap_clear`, and the exact name matched one of them.
///
/// More than one file can answer, and then both are meant. A fixture can shadow
/// a real module, though — `tests/native/private/ir.ccx` also says
/// `module ccx.ir` — so the implemented tree wins when it is among them.
///
/// The text comes back with the path: checking the `module` line already read the
/// file, and the caller needs it again to find the declaration.
fn source_files(project: &host::Project, module: &str) -> Vec<(String, String)> {
    let Some(last) = module.rsplit('.').next() else {
        return Vec::new();
    };
    let Ok(found) = project.find_files(&format!("**/{last}*.ccx"), 16) else {
        return Vec::new();
    };
    let mut files: Vec<(String, String)> = found
        .into_iter()
        .filter_map(|path| {
            let text = project.read_file(&path).ok()?;
            declares_module(&text, module).then_some((path, text))
        })
        .collect();
    if files.iter().any(|(path, _)| is_implementation(path)) {
        files.retain(|(path, _)| is_implementation(path));
    }
    files
}

/// Whether `path` sits in the implemented source tree rather than a fixture.
///
/// By segment, not by substring: a `tests/src/…` tree would otherwise pass for
/// the implementation.
fn is_implementation(path: &str) -> bool {
    let mut under_src = false;
    for segment in path.split('/') {
        match segment {
            "tests" | "test" | "fixtures" => return false,
            "src" => under_src = true,
            _ => {}
        }
    }
    under_src
}

/// Whether `text` opens with `module <module>;`.
fn declares_module(text: &str, module: &str) -> bool {
    declared_module(text).is_some_and(|name| name == module)
}

/// The module `text` says it is, in the `module a.b;` it opens with.
fn declared_module(text: &str) -> Option<String> {
    module_line(text).map(|(name, ..)| name)
}

/// The name in the `module a.b;` that `text` opens with, and its span.
///
/// Only the head of the file is lexed: the declaration precedes every other
/// statement, and a candidate read for this check alone should not cost a full
/// token stream. Measured on `vm-build`: no `module` line sits past the 40th.
fn module_line(text: &str) -> Option<(String, usize, usize)> {
    let head = &text[..head_end(text)];
    let tokens = syntax::lex(head);
    let is = |at: usize, want: &str| tokens.get(at).is_some_and(|token| &head[token.start..token.end] == want);
    if !is(0, "module") {
        return None;
    }
    // Module source keeps each `.` a token of its own.
    let (name, end) = syntax::dotted_name(&tokens, head, 1)?;
    is(end, ";").then(|| (name, tokens[1].start, tokens[end - 1].end))
}

/// The byte offset after the 40th line, or the whole text when it is shorter.
fn head_end(text: &str) -> usize {
    let mut lines = 0;
    for (at, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            lines += 1;
            if lines == 40 {
                return at;
            }
        }
    }
    text.len()
}

fn location(path: &str, text: &str, start: usize, end: usize) -> Location {
    Location { path: path.to_owned(), range: span(text, start, end) }
}

fn span(text: &str, start: usize, end: usize) -> Range {
    Range { start: position(text, start), end: position(text, end) }
}

#[cfg(test)]
#[path = "navigation_test.rs"]
mod tests;

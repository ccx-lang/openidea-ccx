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
//! A member (`.x`, `->x`) is answered from the receiver's type: `self` inside an
//! `impl` block, or a variable whose declaration names a structure in this file.
//! Fields and methods share one namespace, so both are looked up. A receiver whose
//! type is not here — a call's result, an array element, a chain through a field, a
//! qualified type — answers nothing rather than guessing.

use openidea_plugin::providers::{Document, Providers};
use openidea_plugin::text::position;
use openidea_plugin::{Location, Position, Range, host};

use crate::syntax::{self, Decl, Kind, Token};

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
        // `p->x`, `p.x`, `self->x`: a member. The receiver's type decides which
        // structure to look in, so this needs no more than a declaration the file
        // already holds.
        if is_member_access(tokens, text, index) {
            return member(&file, &doc.path, text, tokens, index);
        }
        let word = &text[tokens[index].start..tokens[index].end];
        let Some((left, right)) = qualified_at(tokens, text, index) else {
            // A bare name is answered by this file or by nobody.
            return same_file(&file.declarations, word, tokens[index].start)
                .map(|(from, to)| vec![Location { path: doc.path.clone(), range: span(text, from, to) }])
                .unwrap_or_default();
        };
        // `alias::name` reaches another module when the alias is an import.
        if let Some(module) = syntax::import_aliases(tokens, text).only(&left).map(str::to_owned) {
            // A shared alias names two modules under `#config`, so there is no
            // single answer and none is better than a wrong one.
            let Some(project) = host::project_of(&doc.path) else {
                return Vec::new();
            };
            return source_files(&project, &module)
                .into_iter()
                .flat_map(|(path, target)| {
                    let target_file = syntax::parse(&target);
                    target_file
                        .declarations
                        .iter()
                        .filter(|decl| decl.name == right)
                        .map(|decl| Location { path: path.clone(), range: span(&target, decl.start, decl.end) })
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        // `Counter::new` — the left half names a structure this file defines, and
        // the method is one an `impl` block adds. The language allows no
        // `impl` for another module's structure (`c.ccx`: "impl requires a
        // structure owned by this module"), so no project read is needed.
        file.impls
            .iter()
            .filter(|block| block.ty == left)
            .flat_map(|block| block.methods.iter())
            .filter(|method| method.name == right)
            .map(|method| Location { path: doc.path.clone(), range: span(text, method.start, method.end) })
            .collect()
    }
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
fn member(file: &syntax::File, document: &str, text: &str, tokens: &[Token], index: usize) -> Vec<Location> {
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
            variable => file.type_of(variable, access_start).map(str::to_owned),
        }
    } else if holder == ")" {
        // `next_counter(&meter)->add(14)`: the call's result has the type the
        // callee returns, which the parser recorded for this file's functions.
        let called = called(tokens, text, receiver);
        match called {
            Some(callee) => file.returns(&callee).map(str::to_owned),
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
        let Some(module) = syntax::import_aliases(tokens, text).only(alias).map(str::to_owned) else {
            return Vec::new();
        };
        let Some(project) = host::project_of(document) else {
            return Vec::new();
        };
        return source_files(&project, &module)
            .into_iter()
            .flat_map(|(path, target)| {
                let target_file = syntax::parse(&target);
                let mut found: Vec<Location> = target_file
                    .struct_named(structure)
                    .into_iter()
                    .flat_map(|structure| structure.fields.iter())
                    .filter(|field| field.name == name)
                    .map(|field| Location { path: path.clone(), range: span(&target, field.start, field.end) })
                    .collect();
                found.extend(
                    target_file
                        .impls
                        .iter()
                        .filter(|block| block.ty == structure)
                        .flat_map(|block| block.methods.iter())
                        .filter(|method| method.name == name)
                        .map(|method| Location { path: path.clone(), range: span(&target, method.start, method.end) }),
                );
                found
            })
            .collect();
    }
    // A field, then a method: the two share one namespace, so the order only
    // picks which span to show for a name that would not compile twice.
    let field = file.struct_named(&ty).and_then(|structure| structure.fields.iter().find(|field| field.name == name));
    if let Some(field) = field {
        return vec![Location { path: document.to_owned(), range: span(text, field.start, field.end) }];
    }
    file.impls
        .iter()
        .filter(|block| block.ty == ty)
        .flat_map(|block| block.methods.iter())
        .filter(|method| method.name == name)
        .map(|method| Location { path: document.to_owned(), range: span(text, method.start, method.end) })
        .collect()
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

/// The declaration of `word` in this file, unless the caret is already on it —
/// jumping to where the caret is would leave the reader nowhere to go.
fn same_file(declarations: &[Decl], word: &str, at: usize) -> Option<(usize, usize)> {
    declarations.iter().find(|decl| decl.name == word && decl.start != at).map(|decl| (decl.start, decl.end))
}

/// Whether `text` opens with `module <module>;`.
///
/// Only the head of the file is lexed: the declaration precedes every other
/// statement, and a candidate read for this check alone should not cost a full
/// token stream. Measured on `vm-build`: no `module` line sits past the 40th.
fn declares_module(text: &str, module: &str) -> bool {
    let head = &text[..head_end(text)];
    let tokens = syntax::lex(head);
    let word = |at: usize| -> &str {
        match tokens.get(at) {
            Some(token) => &head[token.start..token.end],
            None => "",
        }
    };
    let ident = |at: usize| tokens.get(at).is_some_and(|token| token.kind == Kind::Ident);
    if word(0) != "module" || !ident(1) {
        return false;
    }
    // The name is dotted, and module source keeps each `.` a token of its own.
    let mut name = word(1).to_owned();
    let mut at = 2;
    while word(at) == "." && ident(at + 1) {
        name.push('.');
        name.push_str(word(at + 1));
        at += 2;
    }
    name == module && word(at) == ";"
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

fn span(text: &str, start: usize, end: usize) -> Range {
    Range { start: position(text, start), end: position(text, end) }
}

#[cfg(test)]
#[path = "navigation_test.rs"]
mod tests;

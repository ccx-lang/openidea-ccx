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

/// Whether the identifier at `index` follows `.` or `->`.
fn is_member_access(tokens: &[Token], text: &str, index: usize) -> bool {
    match index.checked_sub(1).and_then(|at| tokens.get(at)) {
        Some(token) => matches!(&text[token.start..token.end], "." | "->"),
        None => false,
    }
}

/// The declaration of the member named at `index`, following the receiver's type.
///
/// Three ways to reach a member, and each needs the receiver's type:
/// `self->x` inside an `impl` block (the block names the structure), and `p->x` /
/// `p.x` where `p` is a parameter or file-scope variable whose declaration names
/// a structure this file defines. A receiver that is a call, an index, a chain or
/// a qualified type answers nothing — its type is not in this file, and a guess
/// would send the reader somewhere wrong.
fn member(file: &syntax::File, document: &str, text: &str, tokens: &[Token], index: usize) -> Vec<Location> {
    let name = &text[tokens[index].start..tokens[index].end];
    let access = index.checked_sub(1).and_then(|at| tokens.get(at));
    let Some(access) = access else {
        return Vec::new();
    };
    let receiver = access.start.checked_sub(1).and_then(|at| syntax::token_at(tokens, at));
    let Some(receiver) = receiver else {
        return Vec::new();
    };
    if tokens[receiver].kind != Kind::Ident {
        return Vec::new();
    }
    let holder = &text[tokens[receiver].start..tokens[receiver].end];
    // `self` inside a method body is the enclosing block's structure.
    // `self` inside an `impl` block takes the block's structure; in an out-of-line
    // `Counter::add(Counter *self, …)` body there is no block, but the parameter
    // list recorded the receiver's type as a variable.
    let ty = match holder {
        "self" => file
            .impl_at(access.start)
            .map(|block| block.ty.clone())
            .or_else(|| file.type_of("self", access.start).map(str::to_owned)),
        variable => file.type_of(variable, access.start).map(str::to_owned),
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
mod tests {
    use super::*;

    /// A mock project holding `files` (path, text) and a document at `doc`.
    fn project(files: &[(&str, &str)], doc: &str, text: &str) -> (openidea_plugin::mock::MockHost, Document) {
        let mock = openidea_plugin::mock::MockHost::install();
        for (path, body) in files {
            mock.add_file(path, body);
        }
        let document =
            Document { path: format!("/project/{doc}"), language: "ccx".to_owned(), version: 1, text: text.to_owned() };
        (mock, document)
    }

    fn at(line: u32, character: u32) -> Position {
        Position { line, character }
    }

    #[test]
    fn a_caret_on_either_half_names_the_qualified_reference() {
        let text = "module m;\ntypes::Foo x;\ntypes :: Foo y;\n";
        let file = syntax::parse(text);
        let tokens = &file.tokens;
        let index = |character: u32| {
            let offset = openidea_plugin::text::offset(text, at(1, character)).unwrap();
            let index = syntax::token_at(tokens, offset).unwrap();
            qualified_at(tokens, text, index)
        };
        // `types` is at 0..5, `Foo` at 7..10 on line 1.
        assert_eq!(index(2), Some(("types".into(), "Foo".into())));
        assert_eq!(index(8), Some(("types".into(), "Foo".into())));
        // Blanks around `::` do not change the answer.
        assert_eq!(index(9), Some(("types".into(), "Foo".into())));
        let offset = openidea_plugin::text::offset(text, at(2, 10)).unwrap();
        let spaced = syntax::token_at(tokens, offset).unwrap();
        assert_eq!(qualified_at(tokens, text, spaced), Some(("types".into(), "Foo".into())));
    }

    #[test]
    fn a_bare_name_names_nothing_qualified() {
        let text = "int x = 1;\ntypes Foo;\n";
        let file = syntax::parse(text);
        let tokens = &file.tokens;
        let index = |offset: usize| syntax::token_at(tokens, offset).unwrap();
        // Two identifiers side by side are two names, not a qualified one.
        assert_eq!(qualified_at(tokens, text, index(text.find("x ").unwrap())), None);
        assert_eq!(qualified_at(tokens, text, index(text.find("types").unwrap())), None);
    }

    #[test]
    fn a_string_is_not_a_reference() {
        // `lex` keeps a literal whole, so nothing inside it is an identifier.
        let text = "char *s = \"types::Foo\";\n";
        let file = syntax::parse(text);
        let offset = openidea_plugin::text::offset(text, at(0, 14)).unwrap();
        let index = syntax::token_at(&file.tokens, offset).unwrap();
        assert_eq!(file.tokens[index].kind, Kind::Literal);
    }

    #[test]
    fn the_file_that_declares_a_module_is_found_by_its_own_line() {
        // `module ccx.types` lives in `src/types.ccx`: the dotted name is no path
        // suffix, so this is what `find_files` cannot decide alone.
        assert!(declares_module("module ccx.types;\nexport struct Foo {\n    int n;\n};\n", "ccx.types"));
        assert!(declares_module("// a note\nmodule runtime.heap_clear;\n", "runtime.heap_clear"));
        // A trailing comment is not part of the name.
        assert!(declares_module("module ccx.cli; // the shared half\n", "ccx.cli"));
        // A different module, a prefix of it, and a file with none.
        assert!(!declares_module("module ccx.ir;\n", "ccx.ir_attributes"));
        assert!(!declares_module("module ccx.ir_attributes;\n", "ccx.ir"));
        assert!(!declares_module("int x;\n", "ccx.types"));
        assert!(!declares_module("target linux riscv64 lp64;\n", "ccx.types"));
    }

    #[test]
    fn a_bare_name_finds_its_declaration_in_the_same_file() {
        let text = "module ccx.a;\nexport struct Slot {\n    int tag;\n};\nexport int rule(int x) { return x; }\nSlot *s = 0;\nrule(1);\n";
        let file = syntax::parse(text);
        let struct_at = text.find("struct Slot").unwrap() + "struct ".len();
        let rule_at = text.find("export int rule").unwrap() + "export int ".len();
        // A use of the type, and a call of the function.
        assert_eq!(
            same_file(&file.declarations, "Slot", text.find("Slot *s").unwrap()),
            Some((struct_at, struct_at + 4))
        );
        assert_eq!(same_file(&file.declarations, "rule", text.find("rule(1)").unwrap()), Some((rule_at, rule_at + 4)));
        // On the declaration itself there is nowhere to go.
        assert_eq!(same_file(&file.declarations, "Slot", struct_at), None);
        // A name this file does not declare stays unanswered.
        assert_eq!(same_file(&file.declarations, "nope", 0), None);
    }

    #[test]
    fn the_implemented_tree_outranks_a_fixture_claiming_the_same_module() {
        // `tests/native/private/ir.ccx` says `module ccx.ir` as well, and a jump
        // into a fixture would be a wrong answer, not an extra one.
        assert!(is_implementation("src/ir.ccx"));
        assert!(is_implementation("/Volumes/data/code/vm-build/src/ir.ccx"));
        assert!(!is_implementation("tests/native/private/ir.ccx"));
        // The per-platform split has no `src/` between them, so both stand.
        assert!(!is_implementation("runtime/heap_clear.ccx"));
        assert!(!is_implementation("runtime/heap_clear_darwin.ccx"));
        // A test tree with its own `src/` is still a test tree.
        assert!(!is_implementation("tests/src/helper.ccx"));
        assert!(!is_implementation("tests/native/src/ir.ccx"));
    }

    #[test]
    fn a_qualified_name_opens_the_file_whose_module_line_names_that_module() {
        // P1: the file called `cli.ccx` is `module ccx.cli_impl`; `ccx.cli` is in
        // `cli_api.ccx`. A glob by exact file name matched `cli.ccx`, failed the
        // `module` check, and found nothing.
        let types = "module ccx.cli;\nexport int run(int argc)\n{\n    return argc;\n}\n";
        let user = "module ccx.main;\nimport ccx.cli as cli;\nint code = cli::run(1);\n";
        let (_mock, doc) = project(&[("src/cli_api.ccx", types), ("src/main.ccx", user)], "src/main.ccx", user);
        // `int code = cli::run(1);` — `cli` at 11..14, `run` at 16..19. Both
        // halves answer, and 15 is the second colon, so it answers nothing.
        for character in [12, 17] {
            let found = Ccx.definition(&doc, at(2, character));
            assert_eq!(found.len(), 1, "caret at {character}: {found:?}");
            assert!(found[0].path.ends_with("/src/cli_api.ccx"), "{}", found[0].path);
            // `run` on line 1, after `export int `.
            assert_eq!(found[0].range.start.line, 1);
            assert_eq!(found[0].range.start.character, 11);
        }
        assert_eq!(Ccx.definition(&doc, at(2, 15)), []);
    }

    #[test]
    fn a_module_split_over_two_files_answers_with_both() {
        // `runtime.heap_clear` is `heap_clear.ccx` and `heap_clear_darwin.ccx`;
        // both are real definitions, so both are offered.
        let linux = "module runtime.heap_clear;\nvoid zero(void)\n{\n}\n";
        let darwin = "module runtime.heap_clear;\nvoid zero(void)\n{\n}\n";
        let user = "module ccx.main;\nimport runtime.heap_clear as heap_clear;\nheap_clear::zero();\n";
        let (_mock, doc) = project(
            &[("runtime/heap_clear.ccx", linux), ("runtime/heap_clear_darwin.ccx", darwin), ("src/main.ccx", user)],
            "src/main.ccx",
            user,
        );
        let found = Ccx.definition(&doc, at(2, 15));
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn an_alias_two_config_blocks_bind_to_different_modules_answers_nothing() {
        // Which import is live depends on the target triple, which a plugin
        // cannot see, so neither module is the answer.
        let x86 = "module target.x86;\nexport int write(int fd);\n";
        let arm = "module target.arm;\nexport int write(int fd);\n";
        let user = "module ccx.main;\n\
                    #config[target.arch == \"x86_64\"]\nimport target.x86 as target;\n\
                    #config[target.arch == \"aarch64\"]\nimport target.arm as target;\n\
                    target::write(1);\n";
        let (_mock, doc) = project(
            &[("targets/x86.ccx", x86), ("targets/arm.ccx", arm), ("src/main.ccx", user)],
            "src/main.ccx",
            user,
        );
        assert_eq!(Ccx.definition(&doc, at(6, 9)), []);
    }

    #[test]
    fn a_bare_name_opens_its_declaration_in_the_same_file() {
        let text = "module ccx.main;\nexport int rule(int x) { return x; }\nint n = rule(1);\n";
        let (_mock, doc) = project(&[("src/main.ccx", text)], "src/main.ccx", text);
        let found = Ccx.definition(&doc, at(2, 9));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].path.ends_with("/src/main.ccx"));
        assert_eq!(found[0].range.start.line, 1);
    }

    /// The offset of `needle`'s first character, or of its last occurrence.
    fn find(text: &str, needle: &str) -> usize {
        text.find(needle).unwrap_or_else(|| panic!("{needle} not in text"))
    }

    fn last(text: &str, needle: &str) -> usize {
        text.rfind(needle).unwrap_or_else(|| panic!("{needle} not in text"))
    }

    #[test]
    fn a_field_is_reached_through_the_receivers_type() {
        let text = "\
module ccx.main;
struct P {
    int tag;
    struct P *next;
};
void use(struct P *p, struct P *q)
{
    p->tag = q->next->tag;
    p.tag = 1;
}
";
        let (_mock, doc) = project(&[("src/main.ccx", text)], "src/main.ccx", text);
        let field_at = find(text, "int tag;") + "int ".len();
        // `p->tag`, `p.tag`: both spellings, and the field's own name is the answer.
        for needle in ["p->tag", "p.tag"] {
            let offset = last(text, needle) + needle.find("tag").unwrap();
            let found = Ccx.definition(&doc, cursor(text, offset));
            assert_eq!(found.len(), 1, "{needle}: {found:?}");
            assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(field_at), "{needle}");
        }
        // The caret on the field name in its own declaration goes nowhere.
        assert_eq!(Ccx.definition(&doc, cursor(text, field_at)), []);
    }

    #[test]
    fn self_reaches_the_fields_and_methods_of_its_own_impl_block() {
        let text = "\
module ccx.main;
struct Counter {
    int value;
};
impl Counter {
    void add(int n)
    {
        self->value += n;
        self->reset();
    }
    void reset(void)
    {
        self->value = 0;
    }
}
";
        let (_mock, doc) = project(&[("src/main.ccx", text)], "src/main.ccx", text);
        // `self->value`: the field.
        let field_at = find(text, "int value;") + "int ".len();
        let offset = find(text, "self->value +=") + "self->".len();
        let found = Ccx.definition(&doc, cursor(text, offset));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(field_at));
        // `self->reset()`: a method, through the same `->`.
        let method_at = find(text, "void reset(void)") + "void ".len();
        let offset = find(text, "self->reset()") + "self->".len();
        let found = Ccx.definition(&doc, cursor(text, offset));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(method_at));
    }

    #[test]
    fn a_local_declared_in_a_body_is_reached_too() {
        // The parser skips bodies, so this comes from the second pass that reads
        // the tokens for `Name *var` — the only way `head` is known here.
        let text = "\
module ccx.main;
struct Node {
    int tag;
    struct Node *next;
};
void use(void)
{
    struct Node *head = nullptr;
    head->tag = 1;
    struct Node local = {0};
    local.tag = 2;
    head->next->tag = 3;
}
";
        let (_mock, doc) = project(&[("src/main.ccx", text)], "src/main.ccx", text);
        let field_at = find(text, "int tag;") + "int ".len();
        for needle in ["head->tag", "local.tag"] {
            let offset = find(text, needle) + needle.rfind("tag").unwrap();
            let found = Ccx.definition(&doc, cursor(text, offset));
            assert_eq!(found.len(), 1, "{needle}: {found:?}");
            assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(field_at), "{needle}");
        }
        // A chain through a field is not followed: `head->next` is a field, and its
        // type is not tracked, so the second `tag` answers nothing.
        let offset = find(text, "head->next->tag") + "head->next->".len();
        assert_eq!(Ccx.definition(&doc, cursor(text, offset)), []);
    }

    #[test]
    fn a_receiver_of_unknown_type_answers_nothing() {
        // A call's result, an index, and a qualified type: none of their types is
        // in this file, and a guess would send the reader somewhere wrong.
        let text = "\
module ccx.main;
struct P {
    int tag;
};
struct P *make(void);
import ccx.types as types;
void use(struct P *list, int i, struct types::Point *q)
{
    make()->tag = 1;
    list[i].tag = 2;
    q->x = 3;
}
";
        let (_mock, doc) = project(&[("src/main.ccx", text)], "src/main.ccx", text);
        for needle in ["make()->tag", "list[i].tag", "q->x"] {
            let name = needle.rsplit(['.', '>']).next().unwrap();
            let offset = find(text, needle) + needle.rfind(name).unwrap();
            assert_eq!(Ccx.definition(&doc, cursor(text, offset)), [], "{needle}");
        }
    }

    fn cursor(text: &str, offset: usize) -> Position {
        let line = text[..offset].matches('\n').count() as u32;
        let start = text[..offset].rfind('\n').map(|at| at + 1).unwrap_or(0);
        Position { line, character: (offset - start) as u32 }
    }

    #[test]
    fn an_impl_method_is_reached_through_its_structure() {
        let text = "\
module ccx.counter;
struct Counter {
    int value;
};
impl Counter {
    int add(int n)
    {
        self->value += n;
        return self->value;
    }
    Counter *new(void)
    {
        return nullptr;
    }
}
impl Counter {
    int reset(void)
    {
        self->value = 0;
        return self->value;
    }
}
int use(void)
{
    return Counter::new()->value + Counter::add(1) + Counter::reset();
}
";
        let (_mock, doc) = project(&[("src/counter.ccx", text)], "src/counter.ccx", text);
        for (call, definition, name_offset) in [
            ("Counter::new()", "Counter *new(void)", "Counter *".len()),
            ("Counter::add(1)", "int add(int n)", "int ".len()),
            // The second `impl` block of the same structure answers too.
            ("Counter::reset()", "int reset(void)", "int ".len()),
        ] {
            let offset = text.rfind(call).unwrap() + "Counter::".len() + 1;
            let found = Ccx.definition(&doc, cursor(text, offset));
            assert_eq!(found.len(), 1, "{call}: {found:?}");
            assert_eq!(
                openidea_plugin::text::offset(text, found[0].range.start),
                Some(text.find(definition).unwrap() + name_offset),
                "{call}"
            );
        }
        // `add` text appears twice (definition and call); make sure the call site
        // resolves to the definition, not to itself.
        let body = text.find("Counter::add(1)").unwrap() + "Counter::".len();
        let found = Ccx.definition(&doc, cursor(text, body));
        assert!(found[0].range.start.line < cursor(text, body).line);
    }

    #[test]
    fn a_method_defined_outside_the_structure_is_reached_the_same_way() {
        // `int Counter::get(void) const { … }` — the form the language reference
        // documents next to `impl`, and the one `tests/language/members.ccx` uses.
        let text = "\
module tests.members;
struct Counter {
    int value;
    void add(struct Counter *self, int delta);
    int get(const struct Counter *self);
};
void Counter::add(struct Counter *self, int delta)
{
    self->value += delta;
}
int Counter::get(const struct Counter *self)
{
    return self->value;
}
int read(void)
{
    return Counter::get(nullptr) + Counter::add(0);
}
";
        let (_mock, doc) = project(&[("src/members.ccx", text)], "src/members.ccx", text);
        // (call site, definition line, the return type's text before the name)
        for (call, definition, returns) in [
            ("Counter::get(", "int Counter::get(const struct Counter *self)", "int Counter::"),
            ("Counter::add(", "void Counter::add(struct Counter *self, int delta)", "void Counter::"),
        ] {
            let offset = text.rfind(call).unwrap() + "Counter::".len();
            let found = Ccx.definition(&doc, cursor(text, offset));
            assert_eq!(found.len(), 1, "{call}: {found:?}");
            assert_eq!(
                openidea_plugin::text::offset(text, found[0].range.start),
                Some(text.rfind(definition).unwrap() + returns.len()),
                "{call}"
            );
        }
    }
    #[test]
    fn a_member_of_a_qualified_type_resolves_through_the_import() {
        // The shape vm-build writes: the structure is an anonymous aggregate under
        // a typedef, and another module reaches it as `types::Operation`.
        let types = "\
module ccx.types;
export typedef struct {
    unsigned kind;
    int payload;
} Operation;
";
        let main = "\
module ccx.main;
import ccx.types as types;
static unsigned edge(const types::Operation *op)
{
    return op->kind;
}
";
        let (_mock, doc) = project(&[("src/types.ccx", types), ("src/main.ccx", main)], "src/main.ccx", main);
        let kind_at = types.find("unsigned kind;").unwrap() + "unsigned ".len();
        let offset = main.rfind("op->kind").unwrap() + "op->".len();
        let found = Ccx.definition(&doc, cursor(main, offset));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].path.ends_with("/src/types.ccx"), "{}", found[0].path);
        assert_eq!(openidea_plugin::text::offset(types, found[0].range.start), Some(kind_at));
    }

    #[test]
    fn a_typedefed_aggregate_has_fields_too() {
        // `typedef struct { … } Node;` — the tag is absent, so the fields belong to
        // the typedef's name.
        let text = "\
module ccx.main;
typedef struct {
    int tag;
    struct Node *next;
} Node;
int use(Node *head)
{
    return head->tag;
}
";
        let (_mock, doc) = project(&[("src/main.ccx", text)], "src/main.ccx", text);
        let tag_at = text.find("int tag;").unwrap() + "int ".len();
        let offset = text.rfind("head->tag").unwrap() + "head->".len();
        let found = Ccx.definition(&doc, cursor(text, offset));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(tag_at));
    }

    #[test]
    fn a_shadowed_variable_keeps_its_own_type() {
        let text = "\
module m;
struct A { int tag; };
struct B { int tag; };
int first(A *p) { return p->tag; }
int second(B *p) { return p->tag; }
";
        let a_tag = text.find("int tag;").unwrap() + "int ".len();
        let b_tag = text.rfind("int tag;").unwrap() + "int ".len();
        let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
        let first_at = text.find("p->tag").unwrap() + "p->".len();
        let second_at = text.rfind("p->tag").unwrap() + "p->".len();
        let first = Ccx.definition(&doc, cursor(text, first_at));
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(openidea_plugin::text::offset(text, first[0].range.start), Some(a_tag), "first p->tag");
        let second = Ccx.definition(&doc, cursor(text, second_at));
        assert_eq!(second.len(), 1, "{second:?}");
        assert_eq!(openidea_plugin::text::offset(text, second[0].range.start), Some(b_tag), "second p->tag");
    }

    #[test]
    fn a_comma_declared_field_is_recorded() {
        let text = "\
module m;
struct Point { int x, y; };
int use(Point *p) { return p->x + p->y; }
";
        let x_at = text.find("int x, y").unwrap() + "int ".len();
        let y_at = text.find("int x, y").unwrap() + "int x, ".len();
        let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
        let x_use = text.find("p->x").unwrap() + "p->".len();
        let y_use = text.find("p->y").unwrap() + "p->".len();
        let found_x = Ccx.definition(&doc, cursor(text, x_use));
        assert_eq!(found_x.len(), 1, "{found_x:?}");
        assert_eq!(openidea_plugin::text::offset(text, found_x[0].range.start), Some(x_at));
        let found_y = Ccx.definition(&doc, cursor(text, y_use));
        assert_eq!(found_y.len(), 1, "{found_y:?}");
        assert_eq!(openidea_plugin::text::offset(text, found_y[0].range.start), Some(y_at));
    }

    #[test]
    fn an_out_of_line_method_body_finds_self_members() {
        let text = "\
module m;
struct Counter { int value; };
void Counter::add(Counter *self, int n) { self->value += n; }
";
        let value_at = text.find("int value;").unwrap() + "int ".len();
        let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
        let use_at = text.find("self->value").unwrap() + "self->".len();
        let found = Ccx.definition(&doc, cursor(text, use_at));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(value_at));
    }

    #[test]
    fn a_struct_returning_function_does_not_swallow_later_declarations() {
        let text = "\
module m;
struct Box { int n; };
export struct Box create_box(unsigned count) { Box b; return b; }
struct Later { int tag; };
int use(Later *p) { return p->tag; }
";
        let tag_at = text.find("int tag;").unwrap() + "int ".len();
        let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
        let offset = text.rfind("p->tag").unwrap() + "p->".len();
        let found = Ccx.definition(&doc, cursor(text, offset));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(tag_at));
        assert!(
            syntax::parse(text).structs.iter().any(|s| s.name == "Later"),
            "Later must survive the struct-returning function"
        );
    }

    #[test]
    fn static_assert_is_not_a_declaration() {
        let text = "module m;\nstatic_assert(1, \"bad\");\nstruct Box { int n; };\n";
        let file = syntax::parse(text);
        assert!(!file.declarations.iter().any(|d| d.name == "static_assert"), "{:?}", file.declarations);
    }

    #[test]
    fn a_nested_aggregate_does_not_leak_its_members_as_fields() {
        let text = "\
module m;
struct Outer {
    struct {
        int a, b;
    } pair;
    struct Hidden hidden;
    int c;
};
";
        let file = syntax::parse(text);
        let outer = file.structs.iter().find(|s| s.name == "Outer").expect("Outer");
        let names: Vec<&str> = outer.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["pair", "hidden", "c"], "{names:?}");
    }

    #[test]
    fn a_pointer_returning_function_does_not_swallow_later_declarations() {
        let text = "\
module m;
struct Meter { int value; };
struct Counter { int value; };
struct Counter *next_counter(struct Meter *meter)
{
    static Counter c;
    return &c;
}
int main(void)
{
    return 0;
}
";
        let file = syntax::parse(text);
        let names: Vec<&str> = file.declarations.iter().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"next_counter"), "{names:?}");
        assert!(names.contains(&"main"), "{names:?}");
        assert!(file.structs.iter().any(|s| s.name == "Counter"), "{names:?}");
    }

    #[test]
    fn a_parameter_does_not_leak_into_another_function() {
        let text = "\
module m;
struct B { int tag; };
B *p;
struct A { int tag; };
int f(A *p) { return p->tag; }
int g(void) { return p->tag; }
";
        let b_tag = text.find("int tag;").unwrap() + "int ".len();
        let a_tag = text.rfind("int tag;").unwrap() + "int ".len();
        let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
        let in_f = text.find("p->tag").unwrap() + "p->".len();
        let in_g = text.rfind("p->tag").unwrap() + "p->".len();
        let found_f = Ccx.definition(&doc, cursor(text, in_f));
        assert_eq!(found_f.len(), 1, "{found_f:?}");
        assert_eq!(openidea_plugin::text::offset(text, found_f[0].range.start), Some(a_tag), "in f");
        let found_g = Ccx.definition(&doc, cursor(text, in_g));
        assert_eq!(found_g.len(), 1, "{found_g:?}");
        assert_eq!(openidea_plugin::text::offset(text, found_g[0].range.start), Some(b_tag), "in g");
    }

    #[test]
    fn a_qualified_local_is_recorded_without_a_local_structure() {
        let text = "\
module m;
import heap as heap;
int use(void)
{
    heap::Table table;
    return 0;
}
";
        let file = syntax::parse(text);
        assert!(file.variables.iter().any(|v| v.name == "table" && v.ty == "heap::Table"), "{:?}", file.variables);
    }
    #[test]
    fn a_structure_without_an_matching_impl_answers_nothing() {
        let text = "module m;\nstruct Box {\n    int n;\n};\nint use(void)\n{\n    return Other::new();\n}\n";
        let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
        let offset = text.find("Other::new").unwrap() + "Other::".len() + 1;
        assert_eq!(Ccx.definition(&doc, cursor(text, offset)), []);
    }
}

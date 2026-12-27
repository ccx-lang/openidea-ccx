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
                assert_eq!(&text[method.start..method.end], method.name.as_str(), "{}: method span", path.display());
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
    let declarations = receiver.recv_timeout(std::time::Duration::from_secs(5)).expect("the parser did not terminate");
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
    let tokens =
        receiver.recv_timeout(std::time::Duration::from_secs(120)).expect("a file did not finish parsing within 120s");
    println!("{tokens} tokens over the corpus, no hang");
}

#[test]
fn attributes_do_not_hide_the_declaration_behind_them() {
    let text = "module m;\n#attr[noreturn]\nexport void fail(const char *why);\n#config[target.os == \"linux\"]\nimport target.linux;\n";
    let mut found = names(text);
    found.sort();
    assert_eq!(found, ["fail"]);
}

#[test]
fn a_typedef_of_an_enum_declares_its_constants() {
    let text = "module m;\nexport typedef enum { I32, I64 = SIZE(1, 2) + BASE, PTR } Type;\ntypedef enum Mode { ON = 1, OFF, } Mode;\ntypedef struct { int a, b; } Pair;\ntypedef enum Mode Alias;\n";
    let mut found = names(text);
    found.sort();
    // Only the constants: not what their values mention, nor a structure's fields.
    assert_eq!(found, ["Alias", "I32", "I64", "Mode", "OFF", "ON", "PTR", "Pair", "Type"]);
}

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
    let (_mock, doc) = project(&[], "src/a.ccx", text);
    let from = |offset: usize| {
        let found = Ccx.definition(&doc, position(text, offset));
        found.first().map(|found| {
            let at = |position| openidea_plugin::text::offset(text, position).unwrap();
            (at(found.range.start), at(found.range.end))
        })
    };
    let struct_at = text.find("struct Slot").unwrap() + "struct ".len();
    let rule_at = text.find("export int rule").unwrap() + "export int ".len();
    // A use of the type, and a call of the function.
    assert_eq!(from(text.find("Slot *s").unwrap()), Some((struct_at, struct_at + 4)));
    assert_eq!(from(text.find("rule(1)").unwrap()), Some((rule_at, rule_at + 4)));
    // On the declaration itself there is nowhere to go.
    assert_eq!(from(struct_at), None);
    // A name this file does not declare stays unanswered.
    assert_eq!(from(0), None);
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
    let (_mock, doc) =
        project(&[("targets/x86.ccx", x86), ("targets/arm.ccx", arm), ("src/main.ccx", user)], "src/main.ccx", user);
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
    // An index and a qualified type whose module is not in the fixture: neither
    // type is in this file, and a guess would send the reader somewhere wrong.
    // The call's result is answered now that a function records its return type.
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
    let tag_at = find(text, "int tag;") + "int ".len();
    let called_at = find(text, "make()->tag") + "make()->".len();
    let found = Ccx.definition(&doc, cursor(text, called_at));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(tag_at));
    for needle in ["list[i].tag", "q->x"] {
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

#[test]
fn a_method_of_a_qualified_type_resolves_through_the_import() {
    // A field through `types::Operation` is covered; the method half of the same
    // lookup (the target module's `impl` blocks) is what this pins.
    let types = "\
module ccx.types;
export typedef struct {
unsigned kind;
} Operation;
impl Operation {
unsigned is_call(void) { return 1; }
}
";
    let main = "\
module ccx.main;
import ccx.types as types;
static unsigned edge(const types::Operation *op)
{
return op->is_call();
}
";
    let (_mock, doc) = project(&[("src/types.ccx", types), ("src/main.ccx", main)], "src/main.ccx", main);
    let method_at = types.find("unsigned is_call(").unwrap() + "unsigned ".len();
    let offset = main.rfind("op->is_call").unwrap() + "op->".len();
    let found = Ccx.definition(&doc, cursor(main, offset));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].path.ends_with("/src/types.ccx"), "{}", found[0].path);
    assert_eq!(openidea_plugin::text::offset(types, found[0].range.start), Some(method_at));
}

#[test]
fn a_fixture_claiming_the_same_module_does_not_answer() {
    // `tests/native/private/ir.ccx` also says `module ccx.ir`; a jump into a
    // fixture would be a wrong answer, so the implemented tree wins through the
    // real lookup path, not only in `is_implementation` itself.
    let real = "module ccx.ir;\nexport int emit(int n) { return n; }\n";
    let fixture = "module ccx.ir;\nexport int emit(int n) { return n; }\n";
    let user = "module ccx.main;\nimport ccx.ir as ir;\nint n = ir::emit(1);\n";
    let (_mock, doc) = project(
        &[("src/ir.ccx", real), ("tests/native/private/ir.ccx", fixture), ("src/main.ccx", user)],
        "src/main.ccx",
        user,
    );
    let offset = user.find("emit(").unwrap() + 1;
    let found = Ccx.definition(&doc, cursor(user, offset));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].path.ends_with("/src/ir.ccx"), "{}", found[0].path);
}

#[test]
fn a_module_line_without_its_semicolon_is_not_that_module() {
    assert!(!declares_module("module ccx.types\nexport struct Foo {\n    int n;\n};\n", "ccx.types"));
}

#[test]
fn a_member_through_a_call_result_follows_the_return_type() {
    // `next_counter(&meter)->add(14)` and `->value`: the call's result is a
    // Counter, so `add` and `value` are its members.
    let text = "\
module m;
struct Meter {
    int marker;
    struct Counter counter;
};
struct Counter {
    int value;
    void add(struct Counter *self, int delta);
};
void Counter::add(struct Counter *self, int delta) {
    self->value += delta;
}
struct Counter *next_counter(struct Meter *meter) {
    return &meter.counter;
}
int main(void) {
    struct Meter meter = {0};
    next_counter(&meter)->add(14);
    next_counter(&meter)->value = 0;
    return 0;
}
";
    let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
    let add_at = text.find("Counter::add").unwrap() + "Counter::".len();
    let value_at = text.find("int value;").unwrap() + "int ".len();
    let add_use = text.find("->add(").unwrap() + "->".len();
    let found_add = Ccx.definition(&doc, cursor(text, add_use));
    assert_eq!(found_add.len(), 1, "{found_add:?}");
    assert_eq!(openidea_plugin::text::offset(text, found_add[0].range.start), Some(add_at));
    let value_use = text.find("->value").unwrap() + "->".len();
    let found_value = Ccx.definition(&doc, cursor(text, value_use));
    assert_eq!(found_value.len(), 1, "{found_value:?}");
    assert_eq!(openidea_plugin::text::offset(text, found_value[0].range.start), Some(value_at));
}

#[test]
fn a_function_without_a_structure_return_answers_nothing_through_a_call() {
    let text = "\
module m;
struct Box {
    int n;
};
int count(void) {
    return 1;
}
int main(void) {
    return count()->n;
}
";
    let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
    let offset = text.find("->n").unwrap() + "->".len();
    assert_eq!(Ccx.definition(&doc, cursor(text, offset)), []);
}

#[test]
fn a_loop_variable_declared_in_a_for_initialiser_is_recorded() {
    // 8f542f0 made `locals()` skip every `( … )`, so a `for (Node *it = …; …)`
    // initialiser lost its variable: `it->x` answered nothing.
    let text = "\
module m;
struct Node {
    int value;
};
int sum(struct Node *head) {
    int total = 0;
    for (const struct Node *it = head; it != 0; ++it) {
        total += it->value;
    }
    return total;
}
";
    let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
    let value_at = text.find("int value;").unwrap() + "int ".len();
    let offset = text.find("it->value").unwrap() + "it->".len();
    let found = Ccx.definition(&doc, cursor(text, offset));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(value_at));
}

#[test]
fn a_call_through_a_member_or_a_qualified_name_answers_nothing() {
    // `called()` says a member call (`holder.f()`) or a qualified call
    // (`other::f()`) is not a plain file-scope function; its return type is not
    // this file's to know. A same-named local `f` must not lend its type.
    let text = "\
module m;
struct Box {
    int tag;
};
struct Holder {
    int n;
};
struct Other {
    int tag;
};
static struct Box *f(void) {
    return 0;
}
impl Holder {
    struct Other *f(void) { return 0; }
}
int main(void) {
    struct Holder holder = {0};
    holder.f()->tag;
    other::f()->tag;
    f()->tag;
    return 0;
}
";
    let (_mock, doc) = project(&[("src/m.ccx", text)], "src/m.ccx", text);
    let box_tag = text.find("int tag;").unwrap() + "int ".len();
    for needle in ["holder.f()->tag", "other::f()->tag"] {
        let offset = text.find(needle).unwrap() + needle.rfind("tag").unwrap();
        assert_eq!(Ccx.definition(&doc, cursor(text, offset)), [], "{needle}");
    }
    // A plain call still follows the return type.
    let offset = text.rfind("f()->tag;").unwrap() + "f()->".len();
    let found = Ccx.definition(&doc, cursor(text, offset));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(openidea_plugin::text::offset(text, found[0].range.start), Some(box_tag));
}

const MANIFEST: &str = "target t.target\nmodule app.store src/store.ccx\nmodule-part app.store src/store/slots.ccx\nmodule-part app.store src/store/use.ccx\nmodule app.types src/types.ccx\nmodule app.main src/main.ccx\nentry app.main\n";
const STORE: &str = "module app.store;\nimport app.types as types;\n\nstruct Slot {\n    int tag;\n    types::Item *item;\n};\nstatic Slot *current;\nstatic int open_slot(int id);\n";
const SLOTS: &str = "module app.store;\n\nimpl Slot {\n    int id(void) { return self->tag; }\n}\nstatic int open_slot(int id) { return id; }\nSlot *next_slot(void) { return current; }\nexport int load(void) { return 1; }\n";
const USE: &str = "module app.store;\n\nvoid run(Slot *slot, types::Item *item)\n{\n    open_slot(slot->tag);\n    slot->id();\n    current->tag = types::LIMIT;\n    next_slot()->id();\n    item->count = Slot::id(slot);\n}\n";
const TYPES: &str =
    "module app.types;\nexport enum { LIMIT = 4 };\nexport typedef struct Item {\n    int count;\n} Item;\n";
const MAIN: &str = "module app.main;\nimport app.store as store;\nint main(void) { store::Slot *s; s->id(); return store::load() + store::open_slot(1); }\n";

/// Where a jump from the first `name` after `before` in `doc` lands, as
/// `file:line text-of-that-line`.
fn jumps(extra: &[(&str, &str)], doc: &str, before: &str, name: &str) -> Vec<String> {
    let mut files = vec![
        ("build.ccx", MANIFEST),
        ("src/store.ccx", STORE),
        ("src/store/slots.ccx", SLOTS),
        ("src/store/use.ccx", USE),
        ("src/types.ccx", TYPES),
        ("src/main.ccx", MAIN),
    ];
    for (path, text) in extra {
        files.retain(|(known, _)| known != path);
        files.push((path, text));
    }
    let text = files.iter().find(|(path, _)| *path == doc).unwrap().1;
    let from = text.find(before).unwrap();
    let offset = from + text[from..].find(name).unwrap();
    let (_mock, document) = project(&files, doc, text);
    Ccx.definition(&document, position(text, offset + 1))
        .iter()
        .map(|found| {
            let path = found.path.strip_prefix("/project/").unwrap();
            let target = files.iter().find(|(known, _)| *known == path).unwrap().1;
            let start = openidea_plugin::text::offset(target, found.range.start).unwrap();
            let end = openidea_plugin::text::offset(target, found.range.end).unwrap();
            assert_eq!(&target[start..end], name);
            format!(
                "{path}:{} {}",
                found.range.start.line,
                target.lines().nth(found.range.start.line as usize).unwrap()
            )
        })
        .collect()
}

const USED: &str = "src/store/use.ccx";

#[test]
fn a_module_part_reaches_the_names_of_the_other_parts() {
    assert_eq!(jumps(&[], USED, "void run", "Slot"), ["src/store.ccx:3 struct Slot {"]);
    // The prototype stands in the module's file, the body in a part.
    let body = "src/store/slots.ccx:5 static int open_slot(int id) { return id; }";
    assert_eq!(jumps(&[], USED, "{\n", "open_slot"), [body]);
    assert_eq!(jumps(&[], "src/store.ccx", "static int", "open_slot"), [body]);
    // The body itself has nowhere to go, and neither has an unknown name.
    assert!(jumps(&[], "src/store/slots.ccx", "static int", "open_slot").is_empty());
    assert!(jumps(&[], USED, "void run", "slot").is_empty());
}

#[test]
fn a_module_part_uses_the_imports_of_its_module() {
    assert_eq!(jumps(&[], USED, "types::LIMIT", "LIMIT"), ["src/types.ccx:1 export enum { LIMIT = 4 };"]);
    assert_eq!(jumps(&[], USED, "item->count", "count"), ["src/types.ccx:3     int count;"]);
    // An alias the module binds twice stays ambiguous in its parts.
    let twice = STORE.replace("types;\n", "types;\n#config[target.os == \"linux\"]\nimport app.main as types;\n");
    assert!(jumps(&[("src/store.ccx", &twice)], USED, "types::LIMIT", "LIMIT").is_empty());
}

#[test]
fn a_member_is_found_in_whichever_part_declares_it() {
    let method = "src/store/slots.ccx:3     int id(void) { return self->tag; }";
    let field = "src/store.ccx:4     int tag;";
    assert_eq!(jumps(&[], USED, "slot->tag", "tag"), [field]);
    assert_eq!(jumps(&[], USED, "slot->id", "id"), [method]);
    // A file-scope object, a call's result and `Tag::name`, all of other files.
    assert_eq!(jumps(&[], USED, "current->", "tag"), [field]);
    assert_eq!(jumps(&[], USED, "next_slot()->", "id"), [method]);
    assert_eq!(jumps(&[], USED, "Slot::id", "id"), [method]);
    assert_eq!(jumps(&[], "src/store/slots.ccx", "self->", "tag"), [field]);
}

#[test]
fn an_import_reaches_a_name_declared_in_a_part() {
    assert_eq!(
        jumps(&[], "src/main.ccx", "store::load", "load"),
        ["src/store/slots.ccx:7 export int load(void) { return 1; }"]
    );
    assert_eq!(
        jumps(&[], "src/main.ccx", "s->id", "id"),
        ["src/store/slots.ccx:3     int id(void) { return self->tag; }"]
    );
    // One module, one answer: the body, not the prototype as well.
    assert_eq!(
        jumps(&[], "src/main.ccx", "store::open_slot", "open_slot"),
        ["src/store/slots.ccx:5 static int open_slot(int id) { return id; }"]
    );
    // Two manifests that list the same files do not double it.
    let other = MANIFEST.replace("t.target", "u.target").replace("entry app.main\n", "");
    let other = format!("{other}module app.extra src/extra.ccx\n");
    assert_eq!(jumps(&[("other.ccx", &other)], "src/main.ccx", "store::load", "load").len(), 1);
}

#[test]
fn a_test_source_sees_the_whole_module() {
    let test = "module app.store;\n#test\nvoid opens(void) { open_slot(types::LIMIT); }\n";
    let extra = [("tests/store.ccx", test)];
    assert_eq!(jumps(&extra, "tests/store.ccx", "{ open", "open_slot").len(), 1);
    assert_eq!(jumps(&extra, "tests/store.ccx", "types::", "LIMIT").len(), 1);
    // Its own names are not the module's.
    assert!(jumps(&extra, USED, "void run", "run").is_empty());
}

#[test]
fn alternatives_of_a_module_do_not_answer_for_each_other() {
    // One `module` line in two files, but one per target: neither is a part.
    let linux = "module app.clock;\nint ticks(void) { return 1; }\n";
    let darwin = "module app.clock;\nint now(void) { return ticks(); }\n";
    let both = [("src/clock.ccx", linux), ("src/clock_darwin.ccx", darwin)];
    assert!(jumps(&both, "src/clock_darwin.ccx", "return", "ticks").is_empty());
    let mac = "module app.clock src/clock_darwin.ccx\nmodule-part app.clock src/clock/zone.ccx\n";
    let gnu = "module app.clock src/clock.ccx\nmodule-part app.clock src/clock/zone.ccx\n";
    let zone = "module app.clock;\nint zone(void) { return ticks(); }\n";
    let listed = [both[0], both[1], ("mac.ccx", mac), ("gnu.ccx", gnu), ("src/clock/zone.ccx", zone)];
    assert!(jumps(&listed, "src/clock_darwin.ccx", "return", "ticks").is_empty());
    // The shared part cannot tell which of the two it is built with.
    assert!(jumps(&listed, "src/clock/zone.ccx", "return", "ticks").is_empty());
}

#[test]
fn a_manifest_out_of_step_with_the_files_does_not_hide_the_module() {
    let moved = MANIFEST.replace("src/types.ccx", "src/gone.ccx");
    assert_eq!(jumps(&[("build.ccx", &moved)], USED, "types::LIMIT", "LIMIT").len(), 1);
    // A listed file that says it is another module is not a part.
    let stray = SLOTS.replace("app.store", "app.other");
    assert!(jumps(&[("src/store/slots.ccx", &stray)], USED, "slot->id", "id").is_empty());
}

/// Every distinct qualified name and member in the parts `$CCX_CORPUS`'s manifests
/// list, asked as the editor asks it: an answer must point at the name itself.
/// Run it with `--release`.
#[test]
#[ignore]
fn module_parts_of_the_corpus_resolve() {
    let Ok(root) = std::env::var("CCX_CORPUS") else {
        return;
    };
    let root = std::path::Path::new(&root);
    let mock = openidea_plugin::mock::MockHost::install();
    let mut texts = std::collections::HashMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for path in std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() && !name.starts_with('.') && !(dir_is(&path, root) && name == "build") {
                pending.push(path);
            } else if name.ends_with(".ccx") && path.is_file() {
                let text = std::fs::read_to_string(&path).unwrap();
                let path = format!("/project/{}", path.strip_prefix(root).unwrap().display());
                mock.add_file(&path, &text);
                texts.insert(path, text);
            }
        }
    }
    let mut parts: Vec<String> = texts
        .iter()
        .filter(|(path, _)| path.matches('/').count() == 2)
        .flat_map(|(_, text)| text.lines())
        .filter_map(|line| line.strip_prefix("module-part ")?.split_whitespace().nth(1))
        .map(|path| format!("/project/{path}"))
        .collect();
    parts.sort();
    parts.dedup();
    assert!(!parts.is_empty(), "no manifest at the root lists a part");
    let (mut names, mut named, mut members, mut answered, mut slowest) = (0, 0, 0, 0, std::time::Duration::ZERO);
    let mut missing = std::collections::BTreeSet::new();
    for path in &parts {
        let text = &texts[path];
        let doc = Document { path: path.clone(), language: "ccx".to_owned(), version: 1, text: text.clone() };
        let tokens = syntax::lex(text);
        let word = |at: usize| &text[tokens[at].start..tokens[at].end];
        let mut asked = std::collections::HashSet::new();
        for at in 2..tokens.len() {
            let qualified = word(at - 1) == "::";
            if tokens[at].kind != Kind::Ident || !(qualified || is_member_access(&tokens, text, at)) {
                continue;
            }
            if qualified && !asked.insert((word(at - 2), word(at))) {
                continue;
            }
            let start = std::time::Instant::now();
            let found = Ccx.definition(&doc, position(text, tokens[at].start + 1));
            slowest = slowest.max(start.elapsed());
            for found in &found {
                let target = &texts[&found.path];
                let from = openidea_plugin::text::offset(target, found.range.start).unwrap();
                assert!(target[from..].starts_with(word(at)), "{path}: {} answers {found:?}", word(at));
            }
            if qualified {
                names += 1;
                named += usize::from(!found.is_empty());
                if found.is_empty() {
                    missing.insert(format!("{}::{}", word(at - 2), word(at)));
                }
            } else {
                members += 1;
                answered += usize::from(!found.is_empty());
            }
        }
    }
    println!("{} parts: {named} of {names} names, {answered} of {members} members, slowest {slowest:?}", parts.len());
    println!("missing: {missing:?}");
}

fn dir_is(path: &std::path::Path, parent: &std::path::Path) -> bool {
    path.parent() == Some(parent)
}

#[test]
fn an_import_opens_the_module_file() {
    let main = "module app.main;\nimport app.store as storage;\nimport app.clock;\nimport app.gone as gone;\n#config[target.os == \"linux\"]\nimport app.types as storage;\nint main(void) { return 0; }\n";
    let linux = "// one\nmodule app.clock;\n";
    let darwin = "module app.clock;\n";
    let files = [
        ("build.ccx", MANIFEST),
        ("src/main.ccx", main),
        ("src/store.ccx", STORE),
        ("src/store/slots.ccx", SLOTS),
        ("src/store/use.ccx", USE),
        ("src/types.ccx", TYPES),
        ("src/clock.ccx", linux),
        ("src/clock_darwin.ccx", darwin),
    ];
    let (_mock, doc) = project(&files, "src/main.ccx", main);
    let opens = |before: &str, name: &str| -> Vec<(String, u32, u32, u32)> {
        let from = main.find(before).unwrap();
        let offset = from + main[from..].find(name).unwrap();
        Ccx.definition(&doc, position(main, offset + 1))
            .into_iter()
            .map(|found| (found.path, found.range.start.line, found.range.start.character, found.range.end.character))
            .collect()
    };
    // The module's own file, not its parts, at the name in its `module` line.
    let store = [("/project/src/store.ccx".to_owned(), 0, 7, 16)];
    assert_eq!(opens("import app.store", "store"), store);
    assert_eq!(opens("import app.store", "app"), store);
    assert_eq!(opens("import app.store", "storage"), store);
    // Two imports may share an alias; each statement still names one module.
    assert_eq!(opens("import app.types", "storage"), [("/project/src/types.ccx".to_owned(), 0, 7, 16)]);
    // Both alternatives of a module no manifest registers.
    assert_eq!(
        opens("import app.clock", "clock"),
        [("/project/src/clock.ccx".to_owned(), 1, 7, 16), ("/project/src/clock_darwin.ccx".to_owned(), 0, 7, 16)]
    );
    // The words of the statement and a module without a file open nothing.
    assert!(opens("import app.store", "import").is_empty());
    assert!(opens("import app.store", "as ").is_empty());
    assert!(opens("import app.gone", "gone").is_empty());
}

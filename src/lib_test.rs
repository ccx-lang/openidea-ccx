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
fn the_provider_answers_highlights_and_folding_through_its_entry_points() {
    let text = "module m;\nint f(void)\n{\n    return 1;\n}\n";
    // `SyntaxProvider::highlights` is what the IDE calls: the lexer's tokens,
    // not an empty list.
    let provided = Ccx.highlights("ccx", text);
    assert!(!provided.is_empty());
    assert_eq!(provided, lex(text).tokens);
    // `tokens()` is the same list the `tokens` example prints.
    assert_eq!(tokens(text), provided);
    // `folding` goes through the lexer too: a brace inside a string is a literal,
    // so it opens no fold.
    let quoted = "void f(void) {\n  char* s = \"{\";\n}\n";
    assert_eq!(Ccx.folding("ccx", quoted).len(), 1);
}

#[test]
fn braces_in_strings_and_comments_do_not_fold() {
    let text = "void f(void) {\n  char* s = \"{\";\n  // }\n  g();\n}\n";
    let folds = Ccx.folding("ccx", text);
    assert_eq!(folds.len(), 1);
    assert_eq!((folds[0].start_line, folds[0].end_line), (0, 4));
}

#[test]
fn a_manifest_part_directive_is_one_keyword() {
    let text = "module app.a src/a.ccx\n  module-part app.a src/a/b.ccx\nmodule-parts x\n";
    assert_eq!(only(text, Highlight::Keyword), ["module", "module-part", "module"]);
    // The dots of its module and path are not field accesses either.
    assert!(only(text, Highlight::Property).is_empty());
    // `module` can be a variable, and then this subtracts from it.
    assert_eq!(only("x = module-part ;\n", Highlight::Keyword), ["module"]);
}

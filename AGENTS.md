# openidea-ccx — contributor guide

The CCX language plugin for the [OpenIDEA](https://github.com/l0ng-ai/openidea) IDE: file
detection, comments, indentation, highlighting, folding and Go to Declaration. It builds to a
Wasm component (`plugin.toml` id `ccx-lang.ccx`, category `languages`, activated by
`on-language:ccx`).

`README.md` is the user-facing description (what it does, how it colours, how to install).
This file is the short list of what a change has to keep true.

## Plugin documentation

`plugin.toml`, the exports in `src/lib.rs` and the SDK are OpenIDEA's plugin API. Those pages
are the authority; this file does not repeat them.

- Writing plugins, the full reference: <https://github.com/l0ng-ai/openidea/blob/main/plugins/README.md>
- Docs site: <https://openidea.sh/en/plugins> · <https://openidea.sh/zh/plugins> — manifest,
  capabilities, lifecycle, versioning, testing, publishing/packaging, guides/language-features,
  guides/indexing
- Rust SDK: <https://github.com/l0ng-ai/openidea/tree/main/sdk/rust/openidea-plugin>
- WIT interfaces: <https://github.com/l0ng-ai/openidea/tree/main/wit>

## Layout

| Path | What |
| --- | --- |
| `src/lib.rs` | The lexer and `SyntaxProvider::highlights` / `::folding` |
| `src/syntax.rs` | The declaration-level parser: tokens, declarations, structures, `impl` blocks, variables |
| `src/navigation.rs` | The definition provider (`providers` → `definition`) |
| `src/manifest.rs` | Which files make up a module: the manifest's `module` / `module-part` lines |
| `src/lib_test.rs`, `src/syntax_test.rs`, `src/navigation_test.rs`, `src/manifest_test.rs` | Unit tests of each file above, pulled in by `#[cfg(test)] #[path = "…"] mod tests;` |
| `languages/ccx.toml` | The language definition (comments, indent, `[editing]`) |
| `plugin.toml` | The manifest: id, version, `engines.openidea`, `contributes`, capabilities |
| `examples/` | `tokens`, `qualified`, `preview` — print tokens / an HTML fragment to judge colours |
| `.github/workflows/release.yml` | The only workflow: a `v*` tag builds, packs and uploads the `.oiplugin` |
| `dist/plugin.wasm` | Build output. Not committed (`dist/` and `*.oiplugin` are ignored) |

## Rules

- **No `ui-mode` and no `tree-sitter` in `languages/ccx.toml`.** The editor asks a plugin for
  highlights only when the language has no CodeMirror mode, and a bundled grammar's
  `highlights.scm` outranks the provider. Either one makes the plugin dead weight.
- **The SDK tag is tied to the app's plugin API.** `Cargo.toml` pins
  `openidea-plugin = { git = …, tag = "v0.1.59" }` (API 1.22) and `plugin.toml` says
  `engines.openidea = "^1.22"`. The host looks the export up by version
  (`openidea:plugin/syntax-provider@1.22.0`) and silently ignores a wasm built against
  another. Raising the API means raising all three together: the `Cargo.toml` tag,
  `engines.openidea`, and the plugin's own version.
- **Tokens must not overlap** (an SDK requirement). A string literal is one token, so escapes
  inside it cannot be coloured separately; the `preview` example exists to judge such cases.
- **Colours that actually show**: the Islands themes set `--syn-type`, `--syn-variable`,
  `--syn-function-call` and `--syn-namespace` to the editor foreground. That is why a
  qualified name uses `function` and `builtin` rather than `function-call` and `type`.
  A plain `f()` stays `function-call`, uncoloured, as in the C mode.
- **A module path is not a field access**: the dots in `module a.b;` and `import a.b as u;`
  stay plain.
- **The plugin asks for `project.read` and nothing else** — no `network:`, no `process:`.
  Adding a capability needs a reason that holds up in review.
- **Resolution is syntactic and never guesses.** Names are read from a token stream (never
  matched against raw text, so a `::` in a string is not a reference). Anything ambiguous
  answers nothing: two `#config` aliases bound to different modules, a caret already on the
  declaration, a member reached through an index or a chain.
- **A module is what the manifest says.** `module-part` appends files to a module, and
  they resolve as one file. Two files with the same `module` line are not enough: they
  may be alternatives for two platforms, which never answer for each other.
- **The parser must always advance.** It runs under the host's fuel budget (5e9 fuel per
  call; 50 ms soft budget for an edit-path call). A `}` at file scope used to leave the
  cursor where it was and spin until the host killed the call, which the IDE reported as a
  plugin crash. `file()` forces the cursor forward whenever an item leaves it unchanged, and
  `tests` pins that.
- **A declaration is a declaration, not a guess.** `locals()` records a variable only when
  its name is followed by `= ; , ) [` (otherwise `a * b` is a multiplication), and only for
  a structure the file defines or a qualified type the import names. A name declared more
  than once resolves to the nearest declaration at or before the caret that is still in
  scope.
- No `TODO`/`FIXME` in the tree. Comments say why, not what.

## What resolves, and what deliberately does not

- `types::Foo` → the file of that module that declares `Foo`, found through the `import` alias
  of the file or, in a `module-part`, of its module. The root manifests list a module's
  files; one they do not register is found by its own `module` line (`glob` narrows the
  candidates). A `#config` pair that binds one alias to two modules answers nothing.
- The path or alias of an `import` statement → the module's own file, at its `module` line.
- A bare name → its declaration in the file it is written in, or in another part of the module.
- `p.x` / `p->x` → a field or method, from the receiver's type: `self` inside an `impl` block
  or an out-of-line `Tag::name(Counter *self, …)` body, a variable declared as a structure
  (`struct Node *head`, `Node *head`), a typedef of an anonymous aggregate
  (`typedef struct { … } Name;`), a qualified type, a field declared with commas
  (`int x, y;`), or a call of a bare function in the same file whose return type names a
  structure (`next_counter(&meter)->add(14)`).
- Not answered: an array element, a chain through a field, a call of a function that
  returns no structure, and `a.f()->x` / `a::f()->x` (a member or another module's callee).

`README.md` keeps the latest measurement over `vm-build`; update it when the parser changes.
The last one: 19,891 of 28,565 member accesses resolve, none to a different name.

## Checking a change

```sh
cargo test                                   # the corpus tests are ignored
cargo clippy --all-targets -- -D warnings
cargo fmt --check                            # rustfmt.toml: max_width 120
CCX_CORPUS=<vm-build checkout> cargo test corpus -- --ignored   # parser over the real corpus
cargo gamma run                              # mutation testing (~2.9k mutants)
openidea-plugin build                        # release wasm into dist/ + validate the manifest
openidea-plugin check .                      # what a package would need
```

`cargo gamma` is installed as `cargo-gamma`; there is no `gamma.toml`, so the defaults
apply. A mutant that survives is a test to add, not a definition to weaken.

The corpus test asserts only what the source itself answers (every `module X;` is
recognised, every `impl T {` has an `Impl`, every span points at the name it claims), so a
fixture written to agree with the parser cannot satisfy it.

## Commits, version, release

- Conventional Commits, English imperative summary. Scope `language` for the plugin source;
  `docs` / `ci` for those. Body: what changed, why, and the actual command results.
- `version` lives in `plugin.toml` and `Cargo.toml` (keep them equal); `Cargo.lock` follows.
- `release.yml` is the only workflow — no lint, no e2e. A pushed `v*` tag whose name equals
  `v` + `plugin.toml`'s version builds the wasm, runs `cargo test --lib`, packs
  `ccx-lang.ccx-<version>.oiplugin` (signed with `OPENIDEA_PLUGIN_KEY`, publisher
  `ccx-lang`) and uploads it to the release. Tag creation and marketplace publication are
  the maintainer's, not an AI tool's.

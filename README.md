# openidea-ccx

CCX language support for [OpenIDEA](https://github.com/l0ng-ai/openidea).

[CCX](https://ccx-lang.github.io) is a modern C language. It keeps C's
declarations, types, expressions and statements, and adds modules and struct
methods. The syntax is described in the [language reference](https://ccx-lang.github.io/reference/grammar/).

## What it does

- Recognizes `.ccx` files as CCX.
- Comment toggling (`//`, `/* */`), a 4-space indent, and `[editing]` rules for
  continuing a line after `:` and dedenting after `return`, `break`, `case`, …
- Highlighting and folding from the plugin's own lexer (`src/lib.rs`), which
  covers C's tokens plus what C cannot know:
  - the C23 spellings CCX adopts: `bool`, `true`, `false`, `nullptr`,
    `static_assert`, `alignof`, `offsetof`, `unreachable`;
  - `foreach`, and the module words `module`, `import`, `as`, `export`, `impl`;
  - the `#` directives: `#attr[...]`, `#test`, `#mutate[...]`;
  - `heap`, `weak` and `span` — coloured where an element type follows, left as
    ordinary identifiers elsewhere, so `span(1)` stays a function call.

Colours follow the C mode, which highlights through lezer-cpp and the IDE's
highlight style (`src/editor/core/cm/highlight.ts`). The IDE draws every
keyword flavour — statement, storage class, `struct`/`enum`, module word — in
one colour by design, so this lexer reports one keyword class too. What it
sets apart, and the tag it is aiming at:

| | this lexer | the C mode's tag |
| --- | --- | --- |
| `int`, `void`, `char`, `bool`, … | builtin | `PrimitiveType` → `standard(typeName)` |
| `true`, `false`, `nullptr` | keyword (as literals) | `t.null` / `t.bool` |
| `void f(`, `struct P make(` | function | `FunctionDeclarator/Identifier` |
| `f(`, `g(` | function-call | `CallExpression/Identifier` |
| `p.x`, `q->y` | property | `FieldIdentifier` |
| `#attr[...]`, `#test`, `#mutate[...]` | annotation | (`__attribute__` is a keyword there) |
| `heap`, `weak`, `span` | annotation | — |

A module path is not a field access: in `module app.main;` and
`import app.util as u;` the dots stay plain, unlike in `p.x`.

### Qualified names

CCX allows one `::` (`qualified-name = identifier [ "::" identifier ]`), which
reaches a module's exported functions, objects, enum constants and typedef
names. The left is a namespace; the right is classified by shape, because the
exporting module is another file:

| the right of `::` | token | example |
| --- | --- | --- |
| followed by `(` | function | `abi::memcpy(d, s, n)` |
| before a name or `*`, or after `struct`/`union`/`enum` | builtin (a type) | `types::BSS region`, `struct lib::Point` |
| all capitals | constant | `types::BSS_INIT` |
| CamelCase or `_t` | builtin (a type) | `(types::uint64_t)x`, `sizeof source::Location` |
| anything else | variable | `abi::limit` |

The rules were measured on the 54k lines of CCX in `vm-build`: the right side is
followed by `(` 6,400 times, by `*` 3,037 times and by `)` 1,482 times. That last
group is casts and `sizeof`, which a "a name follows" test alone misses — hence
the naming-convention row. The left side appears 28.6 times per 100 lines, which
is why it stays the text colour: colouring it would fill a file with confetti.

### Which classes show, and which do not

The Islands themes set `--syn-type`, `--syn-variable`, `--syn-function-call`
and `--syn-namespace` to the editor foreground, so those four are
indistinguishable from plain text:

| class | Islands Dark | Islands Light |
| --- | --- | --- |
| function | `#7cc0ff` | `#00627a` |
| builtin | `#b0b0f0` | `#000080` |
| property, constant | `#e0a0d6` | `#871094` |
| attribute, macro | `#d6d17a` | `#9e880d` |
| type, variable, function-call, namespace | `#e3e4e8` | `#080808` |

That is why a qualified name uses `function` and `builtin` rather than
`function-call` and `type`: the latter pair would show no colour at all. A plain
`f()` stays `function-call`, uncoloured, exactly as the C mode leaves it; only
the `abi::` form is made visible.

Two things the C mode does that a plugin cannot:

- **Escapes inside strings** (`"\n"`) get their own colour there. `Token`s must
  not overlap, so a nested token is impossible here; the whole literal is one
  string token.
- **A declarator is told from a call by the parse tree.** This lexer looks at
  the words before the name instead (`int f(` declares, `x = f(` calls), so
  `MyType make(` reads as a call. The two colours are close, so this is hard to
  spot — but it is a heuristic, not a parse.

The plugin asks for no `network:`, `process:` or other capability: the
`semantic-tokens`-style providers are not used, and a `syntax-provider` only
receives the document text.

## Why the language definition sets neither `ui-mode` nor `tree-sitter`

Both would win over the plugin's highlighting, and the plugin would then be
dead weight:

- the editor only requests a plugin's highlights when the language has **no**
  CodeMirror mode, so `ui-mode = "C"` (what earlier versions used) makes the
  request never happen;
- a bundled tree-sitter grammar outranks an external provider the same way:
  `SyntaxCache::highlights` tries the grammar's `highlights.scm` first, and a
  plugin is only asked when that yields nothing.

Since a plugin cannot ship a tree-sitter grammar, the lexer here has to cover
C's tokens itself. That is the cost of highlighting CCX's own vocabulary.

## What it does not do yet

- **Structure view and navigation**: no outline (the panel stays empty), no
  go-to-definition. `syntax-provider` can return an outline; recognizing
  declarations is the next step.
- **Completion, hover, diagnostics**: these need a language server for `ccx`.
  The compiler already parses a module, so a server is a wrapper, not a
  rewrite.
- **Semantic colouring of identifiers**: telling a type from a variable needs
  a parse, not a lexer. (`semantic-tokens` would not help either: the editor's
  token-class map has no `keyword` entry, so a plugin cannot colour keywords
  that way.)

## Build

The wasm component is built from `src/lib.rs`; `dist/` is not committed.

```sh
cargo test                      # the lexer, against the SDK's mock host
cargo run --example tokens      # every token of a sample, to check the classes
cargo build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/openidea_plugin_ccx.wasm dist/plugin.wasm
```

`openidea-plugin build` does the same and validates the result.

The SDK comes from the IDE repository, and **the tag must match the app's
plugin API**: the host looks the export up by version
(`openidea:plugin/syntax-provider@1.22.0`), so an SDK from another release
builds a wasm the app ignores without an error. `Cargo.toml` pins `v0.1.59`,
whose API is 1.22; raise it together with `engines.openidea` in `plugin.toml`.
Build with a Rust toolchain that has the `wasm32-wasip2` target
(`rustup target add wasm32-wasip2`).

The **tool** and the **SDK** are independent, and only the SDK has to match the
app. `openidea-plugin 0.1.60` (API 1.23) builds this plugin correctly: `build`
runs cargo with this folder's `Cargo.toml`, and `check` reads the API off the
wasm (`code: dist/plugin.wasm (162.0 KiB, plugin API 1.22)`). A newer tool is
safe; a newer SDK is not. When the app moves to a new API, raise the `Cargo.toml`
tag, `engines.openidea` and the plugin version together and rebuild — an
installed package does not follow the app.

Checked with `openidea-plugin 0.1.60` against a `0.1.59` app: `check .`,
`build` and `pack` pass, and the package it writes has the same entries as the
hand-made zip this repository used before.

## Install

While the plugin is not in the marketplace:

```sh
openidea-plugin check .          # what a package would need, and the capabilities
```

Then Settings › Plugins › _Install Plugin from Disk…_ and pick this folder
(with `dist/plugin.wasm` built), or _Install Plugin from Package File…_ for a
packed `.oiplugin`.

## Release

`.github/workflows/release.yml` is the only workflow: a `v*` tag builds the
wasm, packs `ccx-lang.ccx-<version>.oiplugin` and attaches it to the release.
It runs nothing else — no lint, no e2e.

- The tag must equal the `version` in `plugin.toml`, or the job stops.
- `openidea-plugin` comes from the `SDK_TAG` release's asset, which is a
  predictable place to find a prebuilt tool; its own API does not have to match
  (see Build). The step falls back to `cargo install --git --tag` when that
  release carries no tool.
- Signing is optional here and required in practice: without the
  `OPENIDEA_PLUGIN_KEY` secret the package is unsigned and the marketplace
  refuses it (disk installs only warn). The secret holds what
  `openidea-plugin keygen` writes: the base64 32-byte seed, one line. Its
  publisher must be `ccx-lang`, the prefix of the plugin id.

The official repositories have no author-side template to copy; the steps here
follow `.github/workflows/registry.yml` in `l0ng-ai/openidea-plugins` and
`plugins-index.yml` in `l0ng-ai/openidea`.

## Layout

| Path | What |
| --- | --- |
| `plugin.toml` | The manifest: id `ccx-lang.ccx`, category `languages`, `wasm`, `activation` |
| `languages/ccx.toml` | The language definition, same format as the IDE's own `languages/<id>.toml` |
| `src/lib.rs` | The lexer: `SyntaxProvider::highlights` and `::folding` |
| `examples/tokens.rs` | `cargo run --example tokens`: the tokens of a sample CCX file |
| `examples/qualified.rs` | `cargo run --example qualified`: the same for `abi::memcpy` and friends |
| `examples/preview.rs` | `cargo run --example preview -- <file.ccx> [lines]`: HTML spans, for judging a palette |
| `.github/workflows/release.yml` | The release job: tag → wasm → signed `.oiplugin` on the release |
| `Cargo.toml` | The component's crate; the SDK is a git dependency pinned to the matching tag |

## Licence

Apache-2.0, the same as the CCX compiler.

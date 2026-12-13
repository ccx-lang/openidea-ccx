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

Colours follow the C mode. The IDE draws every keyword flavour — statement,
storage class, `struct`/`enum`, module word — in one colour by design, so this
lexer reports one keyword class as well. What it keeps apart:

- elementary types (`int`, `void`, `char`, `bool`, …) take the builtin colour,
  the one the C grammar gives `PrimitiveType`;
- `true`, `false` and `nullptr` keep the keyword colour the IDE gives literals;
- `#attr[...]`, `#test` and `#mutate[...]` use the annotation colour. The C mode
  colours `__attribute__` as a keyword; these are CCX's annotations, where an
  annotation colour carries more.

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

## Install

While the plugin is not in the marketplace:

```sh
openidea-plugin check .          # what a package would need, and the capabilities
```

Then Settings › Plugins › _Install Plugin from Disk…_ and pick this folder
(with `dist/plugin.wasm` built), or _Install Plugin from Package File…_ for a
packed `.oiplugin`.

## Layout

| Path | What |
| --- | --- |
| `plugin.toml` | The manifest: id `ccx-lang.ccx`, category `languages`, `wasm`, `activation` |
| `languages/ccx.toml` | The language definition, same format as the IDE's own `languages/<id>.toml` |
| `src/lib.rs` | The lexer: `SyntaxProvider::highlights` and `::folding` |
| `Cargo.toml` | The component's crate; the SDK is a git dependency pinned to the matching tag |

## Licence

Apache-2.0, the same as the CCX compiler.

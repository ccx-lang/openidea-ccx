# openidea-ccx

CCX language support for [OpenIDEA](https://github.com/l0ng-ai/openidea).

[CCX](https://ccx-lang.github.io) is a modern C language. It keeps C's
declarations, types, expressions and statements, and adds modules and struct
methods. The syntax is described in the [language reference](https://ccx-lang.github.io/reference/grammar/).

## What it does

- Recognizes `.ccx` files as CCX.
- Comment toggling (`//`, `/* */`) and a 4-space indent.
- Highlighting, by borrowing the IDE's C mode.

No component, so the plugin asks for no `network:`, `process:` or other
capability.

## What it does not do yet

The C mode does not know CCX's own vocabulary, so these are not highlighted:

- the managed-heap and view keywords `heap`, `weak`, `span`, `foreach`;
- declaration prefixes such as `#attr[...]` and `#tensor`;
- the tensor operators `@`.

Highlighting them needs a `syntax-provider` component (a WebAssembly
component that returns highlight tokens), which this plugin does not have
yet. Completion, navigation and diagnostics need a language server for
`ccx`; the compiler parses a module and can emit IR, so a server is the
next step rather than a rewrite.

The IDE parses its own languages with tree-sitter, but a plugin cannot ship
a tree-sitter grammar, so borrowing the C mode is the step before a
`syntax-provider`.

## Install

While the plugin is not in the marketplace:

```sh
openidea-plugin check .          # says what a package would need
```

Then Settings › Plugins › _Install Plugin from Disk…_ and pick this folder,
or _Install Plugin from Package File…_ for a packed `.oiplugin`.

## Layout

| Path | What |
| --- | --- |
| `plugin.toml` | The manifest: id `ccx-lang.ccx`, category `languages` |
| `languages/ccx.toml` | The language definition, same format as the IDE's own `languages/<id>.toml` |

## Licence

Apache-2.0, the same as the CCX compiler.

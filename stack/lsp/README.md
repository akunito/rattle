# lsp

A language server for Rattle source files, `.rt` and `.rs` (issue
[#1163](https://github.com/openrattleorg/rattle/issues/1163)). An editor starts
the `lsp` program and speaks the
[Language Server Protocol](https://microsoft.github.io/language-server-protocol/)
with it over standard input and output. AnTT files have
[a server of their own](../../antt/docs/editor-setup.md).

| Feature | Where the answer comes from |
|---|---|
| Errors and warnings as you type | A command that you give, such as a step of the `rattle` compiler |
| Go to definition | The text of the crate, by names and scopes |
| Hover: the declaration and its doc comment | The same |
| Completion: variables, items, fields, methods, variants, keywords | The same |

## Errors

Put the command after `--`:

```
lsp -- rattle mir src/lib.rt --crate-name hello --output {out} --interface /path/to/core.interface
```

- It runs when typing pauses for 300 ms. A further change stops it and starts
  again.
- It runs in a copy of the workspace that has the editor's text of each open
  file, so nothing has to be saved. All other files are links, so the copy is
  cheap, but a command that writes to one of them writes to your workspace.
- `{out}` is a file that is thrown away with the copy.
- It reads what the compiler prints: `error: MESSAGE` or
  `error[CODE]: MESSAGE`, then ` --> FILE:LINE:COLUMN`.
- The command comes from your editor's settings alone. Nothing in a workspace
  can choose what runs, but the command itself reads the workspace's files.

Without a command, everything else still works.

## What it does not know

It has no types. `x.len` therefore leads to every field and method `len` of the
crate, and completion after `x.` offers those of all types; after `self.` and
`Self::` only the type's own. Items that a macro writes, names renamed with `as`
and generic parameters are not found. When the crate has no such name, the rest
of the workspace is searched. The check needs symbolic links, so it runs on
macOS and Linux only.

## Use it in an editor

Build it with `stack/test.sh lsp`; with `STACK_OUT=DIR` the program is
`DIR/lsp`. Give an editor's generic language client that path, `--` and the
command as arguments, for files that end in `.rt`, and the folder that the
command's paths start from as the workspace.

Nothing here is proved. Tests: `stack/test.sh lsp`. Negative controls:
`stack/controls.py lsp`.

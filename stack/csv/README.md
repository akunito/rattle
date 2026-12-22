# csv

CSV (RFC 4180) reading and writing in plain Rust, standard library only and pure: no I/O, the bytes are arguments. Tracking: no issue yet.

| Module | What | Notes |
|---|---|---|
| `reader` | `Reader`, `Record`, `Limits`, `Error`, `ErrorKind` | An incremental reader over bytes that may arrive in any split; it returns a record as soon as its line break arrives and says how many bytes it used |
| `writer` | `Writer` | Writes one record at a time with a CRLF; a field holding the delimiter, a `"`, CR or LF, or starting with U+FEFF (which would otherwise read as a byte order mark), is enclosed in double quotes with each `"` doubled |
| (root) | re-exports of the above | `Reader::with_header` keeps the first row for lookup by name through `get` |

## Reading

`Reader::new(delimiter, limits)` reads records; `feed` takes bytes from the front of a slice and returns how many it used and a record if one is complete, so the caller feeds the rest; a byte order mark at the start of the input, which spreadsheet exports often add, is skipped; `finish` signals the end of the input and completes a last record that has no trailing line break. CRLF and LF both end a record, and a bare CR ends one too. A `"` inside an unquoted field, bytes after a closing quote and a quoted field left open at the end of the input are each refused with the 1-based physical line number, as are a field over `Limits::max_field_bytes`, a record over `Limits::max_fields` and more than `Limits::max_records` records (the header row counts), each at the first byte past the limit, so the reader holds at most one record of `max_fields` fields of `max_field_bytes` bytes. A field's bytes must be valid UTF-8.

## Writing and the formula guard

`Writer::record(&fields)` writes one record as CSV text. With `with_formula_guard(true)`, a field whose first character is `=`, `+`, `-`, `@`, tab or CR is prefixed with a `'`, so a spreadsheet shows it as text and not as a formula; the prefix sits inside the quotes when the field needs quoting. The guard looks at the start of each field as the writer's delimiter splits them: **a spreadsheet that splits on another character** (`;` in many locales) may find a formula inside a field, so write with the delimiter it uses. A record of one empty field is written `""`, not as a blank line.

`Reader::new` and `Writer::new` panic on a delimiter that is not an ASCII byte other than `"`, CR and LF, and `Writer::record` panics on an empty field list: a record has at least one field (RFC 4180 section 2), so write `&[""]` for one empty field.

## Tests

`stack/test.sh csv`. They check the examples of RFC 4180 section 2, every split of the input down to a byte at a time, round trips through the writer, the limits, the malformed input with its line numbers, the header lookup, the configurable delimiter, the formula guard, and the panics on a bad delimiter or an empty field list.

# base64

Base64 (RFC 4648) for every crate here that needs it: keys, signatures, cookies, tokens, mail and header fields. No I/O and no dependency.

| Function | What it does | Used for |
|---|---|---|
| `encode`, `decode` | The standard alphabet with `=` at the end. `decode` takes exactly what `encode` writes | PEM files, SCRAM, the WebSocket key, secret stores, item values, mail |
| `url::encode`, `url::decode`, `url::encoded_len` | The alphabet of section 5 (`-` and `_`), without `=`. `url::decode` takes exactly what `url::encode` writes | Signed cookies, tokens, passkeys |
| `decode_lenient` | The standard alphabet, but `=` may be missing and the unused bits of the last character may be set | Structured header fields only (RFC 9651 section 4.2.7) |

A text that is refused gives `NotCanonical`, which says nothing about the text.

## One spelling

Two different texts never decode to the same bytes in `decode` and `url::decode`: no white space, no other alphabet, no missing or extra `=`, and the unused bits of the last character are zero. Otherwise a signed cookie or a key would have a second spelling that also passes.

## Keys

Private keys and secrets go through this crate. The value of a character is computed, not looked up: no branch and no table index in the source depends on it. The time depends on the length, on the `=`, and on whether the text is valid. This is a property of the source. Nobody has read the machine code or measured it.

## Tests

`stack/test.sh base64` and `stack/controls.py base64`. The tests are those of the readers and writers that this crate replaced: the RFC's examples, every length up to 300 bytes, each list of refused texts, and a count that shows one spelling for each run of one or two bytes.

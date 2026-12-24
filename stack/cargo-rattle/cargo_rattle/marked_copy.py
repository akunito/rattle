# Copyright 2026 Zdgsd
# SPDX-License-Identifier: Apache-2.0
"""A copy of a package's source in which each piece of code reports that it ran.

Owns: where a mark may stand, and the refusal where none can.
Never: counting or printing the marks (coverage, coverage_report).
"""

import posixpath
import re

# The compiler has no coverage counters, and none are asked of it: its code generators are proved, and
# counters would change what is proved. So `coverage` marks the source. It copies the package's own
# crates into target/coverage/marked, puts a call before each statement of the copy, and before the
# value of each match arm and closure without braces, on the same line, and builds that copy as `build`
# does. A mark that runs for the first time adds its number to a file, at once: an abort or
# `std::process::exit` does not lose that a line ran. How often it ran is written in steps, as each
# write opens the file: up to 32 every time, from there on when the count has grown by a 32nd to a
# 16th. The rest follows when `main` ends; a program that ends in another way leaves it out.

_COVER_MODULE = "rattle_coverage_marks"
_COVER_TOKEN = re.compile(r'''
    (?P<space>\s+|//[^\n]*)
  | (?P<comment>/\*)
  | (?P<raw>(?:b|c)?r(?P<hashes>\#*)")
  | (?P<text>(?:b|c)?")
  | (?P<char>b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'\n])')
  | (?P<life>'\w+)
  | (?P<word>(?:r\#)?[^\W\d]\w*)
  | (?P<number>\d\w*(?:\.\d\w*)?)
  | (?P<sign>::|->|=>|==|!=|<=|>=|&&|\|\||\.\.=|\.\.\.|\.\.|.)
''', re.X | re.S)
_COVER_HIT = re.compile(r"([0-9]{1,9})(?:\+([0-9]{1,19}))?")
_COVER_CLAUSES = ("always", "canceled", "panics_only_if", "spec", "total_if")
_COVER_ITEMS = ("pub", "final", "fn", "struct", "enum", "trait", "impl", "type", "static", "mod",
                "ghost", "use", "extern")
# after these words an expression starts, so a brace there opens a block and no struct
_COVER_BEFORE_VALUE = ("return", "break", "in", "as", "move", "mut", "ref", "else", "async", "unsafe",
                       "loop", "do", "finally", "const", "dyn", "let", "if", "while", "match", "for")
_COVER_BLOCK_LIKE = ("if", "match", "while", "loop", "for", "unsafe", "do", "const")
_COVER_CLOSER = {"(": ")", "[": "]", "{": "}"}


class CannotMark(Exception):
    """The reader below met something that it does not know: that file gets no marks."""

    def __init__(self, line):
        super().__init__(line)
        self.line = line


def _antt_end(text, start):
    """Where the "{ .. }" of antt at "start" ends. Its comments and strings are not Rattle's."""
    depth, i = 0, start
    while i < len(text):
        if text.startswith("{-", i):
            inner, i = 1, i + 2
            while inner and i < len(text):
                step = {"{-": 1, "-}": -1}.get(text[i:i + 2], 0)
                inner, i = inner + step, i + (2 if step else 1)
            continue
        c = text[i]
        if text.startswith("--", i) and (i == start or text[i - 1] in " \n(){}.;,@"):
            i = text.find("\n", i)
            if i < 0:
                break
        elif c == '"':
            i += 1
            while i < len(text) and text[i] not in '"\n':
                i += 2 if text[i] == "\\" else 1
        elif c == "\u00ab":
            while i < len(text) and text[i] not in "\u00bb\n":
                i += 1
        elif c == "b" and re.match(r"b'(?:\\.|[^\\'])'", text[i:i + 5]) and text[i - 1] in " \n(){}.;,@":
            i += 3 if text[i + 2] != "\\" else 4
        elif c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    raise CannotMark(text.count("\n", 0, start) + 1)


class _Marks:
    """Finds where the statements of one source file start. It follows the compiler's parser
    (rattle/compiler/syntax/src/parser) as far as that needs, and knows no types.

    "places": [offset, line, end] for each statement, and for the value of a match arm or a closure
    that has no braces: a mark needs a pair there, and "end" is where it closes (else None).
    "modules": (folders, name, path) of each "mod x;"; "constant": how many "const fn"s have no marks;
    "mains": where the body of each "fn main" outside of any braces starts."""

    def __init__(self, text, rust=False):  # "rust": a .rs file, which has no contracts and no antt
        self.text, self.tokens, self.rust = text, [], rust
        self.places, self.modules, self.mains = [], [], []
        self.constant = 0
        self.at, self.inside, self.nested = 0, [], 0
        self.quiet = 0  # above 0 in code that is read and not marked
        self.scan()
        try:
            self.items(None)
        except RecursionError:
            raise CannotMark(self.line()) from None

    # tokens: (kind, text, offset)
    def scan(self):
        text, i = self.text, 0
        if text.startswith("#!") and not re.match(r"#!\s*\[", text):
            i = text.find("\n") if "\n" in text else len(text)
        nested = 0
        signature = False  # words such as "always" open a contract only there; elsewhere they are names
        while i < len(text):
            found = _COVER_TOKEN.match(text, i)
            kind, start, i = found.lastgroup, i, found.end()
            if found.group("raw"):
                kind = "text"
                end = text.find('"' + found.group("hashes"), i)
                i = end + 1 + len(found.group("hashes")) if end >= 0 else -1
            elif kind == "text":
                while i < len(text) and text[i] != '"':
                    i += 2 if text[i] == "\\" else 1
                i = i + 1 if i < len(text) else -1
            elif kind == "comment":
                depth = 1
                while depth and i < len(text):
                    step = {"/*": 1, "*/": -1}.get(text[i:i + 2], 0)
                    depth, i = depth + step, i + (2 if step else 1)
                if depth:
                    i = -1
            if i < 0:
                raise CannotMark(text.count("\n", 0, start) + 1)
            if kind in ("space", "comment"):
                continue
            word = text[start:i]
            if word == "{" and not self.rust and self.opens_antt(signature):
                i = _antt_end(text, start)
                kind, word = "antt", "{}"
            elif word in ("fn", "->"):
                signature = True
            elif word == "{" or (word == ";" and not nested):  # not the ";" of "[T; N]"
                signature, nested = False, 0
            nested = max(nested + {"(": 1, "[": 1, ")": -1, "]": -1}.get(word, 0), 0)
            self.tokens.append((kind, word, start))
        self.tokens.append(("end", "", len(text)))

    def opens_antt(self, signature):
        """Whether the brace after the tokens so far holds antt: "requires {", "ensures * name {",
        "ghost x: {" and its "= {", "for \"C\" {", "prove! {"."""
        words = [t[1] for t in self.tokens[-6:]]
        kinds = [t[0] for t in self.tokens[-6:]]
        if words[-2:] == ["prove", "!"] or (kinds[-1:] == ["text"] and words[-2:-1] == ["for"]):
            return True
        if words[-1:] == [":"] and words[-3:-2] == ["ghost"]:
            return True
        if words[-1:] == ["="] and (words[-3:-2] == ["ghost"]
                                    or (kinds[-2:-1] == ["antt"] and words[-5:-4] == ["ghost"])):
            return True
        back = len(words)
        if back and kinds[-1] == "word" and words[-1] not in _COVER_CLAUSES + ("requires", "ensures", "ghost"):
            back -= 1
        if back and words[back - 1] == "*":
            back -= 1
        if not back or kinds[back - 1] != "word":
            return False
        before = words[back - 2] if back > 1 else ""
        if words[back - 1] in ("requires", "ensures", "ghost"):
            return True
        return signature and words[back - 1] in _COVER_CLAUSES and (before in (")", "}", "{}", ">", ",", "]", "!")
                                                                    or kinds[back - 2:back - 1] == ["word"])

    def line(self):
        return self.text.count("\n", 0, self.tokens[self.at][2]) + 1

    def word(self, ahead=0):
        kind, word, _ = self.tokens[min(self.at + ahead, len(self.tokens) - 1)]
        return word if kind in ("word", "sign", "antt") else ""

    def kind(self, ahead=0):
        return self.tokens[min(self.at + ahead, len(self.tokens) - 1)][0]

    def next(self):
        if self.kind() == "end":
            raise CannotMark(self.line())
        self.at += 1

    def expect(self, word):
        if self.word() != word:
            raise CannotMark(self.line())
        self.next()

    def group(self):
        """Skip "( .. )", "[ .. ]" or "{ .. }", or one other token."""
        closers = []
        while True:
            word = self.word()
            if word in _COVER_CLOSER:
                closers.append(_COVER_CLOSER[word])
            elif word in (")", "]", "}") and (not closers or closers.pop() != word):
                raise CannotMark(self.line())
            self.next()
            if not closers:
                return

    def angles(self):
        """Skip "< .. >"."""
        depth = 0
        while True:
            word = self.word()
            depth += {"<": 1, ">": -1, ">=": -1}.get(word, 0)
            if word == ">=" and depth == 0:
                raise CannotMark(self.line())
            self.group()
            if depth == 0:
                return

    def attributes(self):
        """Skip attributes, and say whether they leave this out of a program (tests), and the file
        that a "#[path = ..]" names."""
        left_out, path = False, None
        while self.word() == "#":
            start = self.at
            self.next()
            if self.word() == "!":
                self.next()
            self.group()
            words = [t[1] for t in self.tokens[start:self.at]]
            if words[1:] in (["[", "test", "]"], ["[", "cfg", "(", "test", ")", "]"]):
                left_out = True
            if words[1:4] == ["[", "path", "="]:
                path = words[4].strip('"')
        return left_out, path

    # items
    def items(self, closer):
        while self.kind() != "end" and self.word() != closer:
            if self.word() == "}":
                raise CannotMark(self.line())
            self.item()
        if closer is not None:
            self.expect(closer)

    def item(self):
        left_out, path = self.attributes()
        if self.word() == "}" or self.kind() == "end":
            return
        self.quiet += left_out
        try:
            self.declaration(path)
        finally:
            self.quiet -= left_out

    def declaration(self, path):
        constant = assembly = False
        while True:
            word = self.word()
            if word == "pub":
                self.next()
                if self.word() == "(":
                    self.group()
            elif word == "const" and self.word(1) in ("fn", "async", "unsafe", "extern"):
                constant = True
                self.next()
            elif word == "asm" and self.word(1) == "fn":
                assembly = True
                self.next()
            elif word in ("final", "async", "unsafe") or (word == "safe" and self.word(1) in ("fn", "static")):
                self.next()
            elif word == "extern" and self.kind(1) == "text" and self.word(2) == "fn":
                self.next()
                self.next()
            elif word == "extern" and self.word(1) == "fn":
                self.next()
            else:
                break
        if word == "fn":
            self.function(constant, assembly)
        elif word == "mod":
            self.next()
            name = self.word()
            self.next()
            if self.word() == ";":
                self.next()
                if not self.quiet:
                    self.modules.append((tuple(self.inside), name, path))
                return
            self.expect("{")
            self.inside.append(name)
            self.items("}")
            self.inside.pop()
        elif word in ("impl", "trait") or (word == "extern" and self.word(1) != "crate"):
            self.header()
            if self.word() == ";":
                self.next()
            else:
                self.expect("{")
                self.nested += 1
                self.items("}")
                self.nested -= 1
        elif word in ("struct", "enum", "union"):
            self.header()
            self.group()
        elif word in ("type", "const", "static", "use", "ghost", "extern"):
            self.to_semicolon()
        elif self.kind() == "word":  # a macro call, or macro_rules
            while self.word() not in ("(", "[", "{", "{}"):
                if self.kind() not in ("word", "sign") or self.word() in ("", ";", "}"):
                    raise CannotMark(self.line())
                self.next()
            braces = self.word().startswith("{")
            self.group()
            if self.word() == ";" and not braces:
                self.next()
        elif word == ";":
            self.next()
        else:
            raise CannotMark(self.line())

    def to_semicolon(self):
        while self.word() != ";":
            self.group()
        self.next()

    def header(self):
        """Go to the "{" or ";" that ends an item's header."""
        while self.word() not in ("{", ";"):
            if self.word() == "<":
                self.angles()
            else:
                self.group()

    def function(self, constant, assembly):
        self.next()
        main = self.word() == "main" and not (self.nested or self.inside or self.quiet)
        self.next()
        self.header()
        if self.word() == ";":
            return self.next()
        if assembly:
            return self.group()
        if constant and not self.quiet:
            self.constant += 1
        self.quiet += constant
        self.block(main)
        self.quiet -= constant

    # statements and expressions
    def block(self, main=False):
        self.expect("{")
        self.nested += 1
        start = self.tokens[self.at - 1][2] + 1
        while self.word() == "#" and self.word(1) == "!":  # and no further: the next ones are a statement's
            self.next()
            self.next()
            self.group()
            start = self.tokens[self.at - 1][2] + 1
        if main:
            self.mains.append(start)
        while self.word() != "}":
            self.statement()
        self.nested -= 1
        self.next()

    def statement(self):
        if self.word() == ";":
            return self.next()
        start = self.at
        left_out, _ = self.attributes()
        word, second = self.word(), self.word(1)
        is_item = (word in _COVER_ITEMS and not (self.rust and word in ("ghost", "final"))) or (word == "const" and second not in ("{", "{}")) \
            or (word == "unsafe" and second != "{") or (word == "async" and second in ("fn", "unsafe")) \
            or (word == "asm" and second == "fn") or (word == "macro_rules" and second == "!")
        if is_item:
            self.at = start
            return self.item()
        if word == "prove" and second == "!":
            self.next()
            self.next()
            self.group()
            if self.word() == ";":
                self.next()
            return
        self.quiet += left_out
        if not self.quiet:
            self.places.append([self.tokens[start][2], self.line(), None])
        self.expression((";", "}"), True, True)
        self.quiet -= left_out
        if self.word() == ";":
            self.next()

    def expression(self, ends, structs, starts=False):
        """Read up to one of "ends", which stays unread, or, without "structs" (a condition), up to
        the "{" of the body. "starts": a statement or an arm, which ends at the "}" of an "if", a
        "match" or such a thing at its start, unless a "." or a "?" follows."""
        value = False  # whether the token before ended a value
        while True:
            word, kind = self.word(), self.kind()
            if word in ends:
                return
            if kind == "end" or word in (")", "]", "}"):
                raise CannotMark(self.line())
            first, starts = starts, False
            if first and kind == "life":
                self.next()
                self.expect(":")
                word, kind = self.word(), self.kind()
            if word == "{" and value and not structs:
                return
            whole = False  # a block-like expression, or a macro call with braces
            if word == "{" and value:  # a struct: its fields are expressions
                self.next()
                self.expression(("}",), True)
                self.next()
            elif word == "{":
                self.block()
                whole = value = True
            elif word in ("(", "["):
                self.next()
                self.expression((_COVER_CLOSER[word],) + ((";",) if word == "[" else ()), True)
                while word == "[" and self.word() != "]":  # the length is a constant
                    self.group()
                self.next()
                value = True
            elif kind == "word" and not word.startswith("r#") and self.before() != "." \
                    and (word in _COVER_BLOCK_LIKE or word == "let"):
                whole = value = self.keyword(word)
            elif kind == "word" and self.word(1) == "!" and self.word(2) in ("(", "[", "{", "{}") \
                    and word not in _COVER_BEFORE_VALUE:
                self.next()
                self.next()
                whole = self.word().startswith("{")
                self.group()
                value = True
            elif word == "#":
                self.attributes()
                starts = first
                continue
            elif word in ("|", "||") and not value:
                value = self.closure(word, ends, structs)
            elif word == "::" and self.word(1) == "<":
                self.next()
                self.angles()
                value = True
            elif word == "<" and not value:  # <T as Trait>::name
                self.angles()
                value = True
            elif word == "<" and self.word(1) == "<" \
                    and self.tokens[self.at + 1][2] == self.tokens[self.at][2] + 1:  # a shift
                self.next()
                self.next()
                value = False
            else:
                value = (kind in ("word", "number", "text", "char", "life", "antt") or word == "?") \
                    and (word not in _COVER_BEFORE_VALUE or self.before() == ".")
                self.next()
            if first and whole and self.word() not in (".", "?"):
                return

    def before(self):
        return self.tokens[self.at - 1][1] if self.at else ""

    def keyword(self, word):
        """What starts with "if", "match", "let" and the like. True when it is a value by now."""
        self.next()
        if word == "let":
            self.pattern(("=", ";"))
            return False
        if word == "const":
            if self.word() != "{":
                return False
            self.group()
            return True
        if word in ("unsafe", "loop"):
            self.block()
            return True
        if word == "do":
            self.block()
            self.expect("finally")
            self.block()
            return True
        if word == "for" and self.word() == "<":  # for<'a> fn(&'a u8)
            self.angles()
            return False
        if word == "for":
            self.pattern(("in",))
            self.next()
        self.expression((), False)
        if word == "match":
            self.match_arms()
            return True
        self.block()
        if word == "if" and self.word() == "else":
            self.next()
            if self.word() == "if":
                return self.keyword("if")
            self.block()
        return True

    def pattern(self, ends):
        """Skip a pattern and its type."""
        while self.word() not in ends:
            if self.word() == "<":
                self.angles()
            else:
                self.group()

    def closure(self, word, ends, structs):
        """Read a closure's head, and its value too unless that starts with a brace. True when the
        value was read."""
        self.next()
        if word == "|":
            self.pattern(("|",))
            self.next()
        if (not self.rust and self.contract()) or self.word() in ("->", "ghost"):
            self.header()
            self.block()
            self.at -= 1  # the block is a value: let its "}" be read as the end of one
            self.tokens[self.at] = ("text", "", self.tokens[self.at][2])
            return False
        if self.word() == "{":
            return False
        self.value(ends + (",",), structs)
        return True

    def contract(self):
        """After a closure's head too, "total_if {" and the like open antt. Only here is it known
        that a closure stands before them, so their tokens are put right now. True if there are any."""
        at = self.at
        while self.tokens[at][1] in _COVER_CLAUSES + ("requires", "ensures"):
            brace = at + 1
            while self.tokens[brace][1] == "*" or (self.tokens[brace][0] == "word" and brace < at + 3):
                brace += 1
            kind, word, start = self.tokens[brace]
            if word == "{":
                end, after = _antt_end(self.text, start), brace
                while self.tokens[after][2] < end:
                    after += 1
                self.tokens[brace:after] = [("antt", "{}", start)]
            elif kind != "antt":
                break
            at = brace + 1
        return at > self.at

    def value(self, ends, structs, starts=False):
        """Read the value of an arm or a closure that has no braces, and give it a mark. In braces
        it means the same: its temporaries are dropped at its end with and without them."""
        place = [self.tokens[self.at][2], self.line(), None]
        if not self.quiet:
            self.places.append(place)
        self.expression(ends, structs, starts)
        place[2] = self.tokens[self.at][2]

    def match_arms(self):
        self.expect("{")
        while self.word() != "}":
            left_out, _ = self.attributes()
            self.pattern(("=>", "if"))
            if self.word() == "if":
                self.next()
                self.expression(("=>",), True)
            self.next()
            self.quiet += left_out
            if self.word() in ("{", "unsafe", "loop", "do"):  # what is in the braces has marks
                self.expression((",", "}"), True, True)
            else:
                self.value((",", "}"), True, True)
            self.quiet -= left_out
            if self.word() == ",":
                self.next()
        self.next()


def marked_text(text, places, first, mains=()):
    """"text" with a mark before each place, numbered from "first", and at each of "mains" what
    writes the last counts when that body ends. No line moves."""
    added = [(end, 0, "}") for _, _, end in places if end is not None]
    added += [(start, 0, " let _rattle_coverage_end = crate::%s::End;" % _COVER_MODULE) for start in mains]
    for number, (offset, _, end) in enumerate(places, first):
        added.append((offset, 1, "%scrate::%s::ran(%d); " % ("" if end is None else "{ ", _COVER_MODULE, number)))
    out, last = [], 0
    for offset, _, mark in sorted(added):  # where one value ends and another starts, the end is first
        out += [text[last:offset], mark]
        last = offset
    return "".join(out) + text[last:]


def marks_module(count, base, record, below=()):
    """The module that a marked crate ends with. "record": the file that gets the numbers. A line "7"
    there is one more hit of mark 7, and "7+4" is four more; "start" and "end" stand there once for
    each process and crate. "below": the crates that this one uses and that have such a module too."""
    name = str(record).replace("\\", "\\\\").replace('"', '\\"')
    return """
pub mod %s {
    use ::std::io::Write;
    use ::std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    static HITS: [AtomicU64; %d] = [const { AtomicU64::new(0) }; %d];
    static STARTED: AtomicBool = AtomicBool::new(false);
    static FINISHED: AtomicBool = AtomicBool::new(false);
    const ENDED: u64 = 1 << 63; // a counter from there on was written by "end"
    fn in_steps(hits: u64) -> u64 {
        if hits < 32 {
            return hits;
        }
        let low = 59 - hits.leading_zeros();
        (hits >> low) << low
    }
    pub fn ran(mark: usize) {
        let before = HITS[mark].fetch_add(1, Ordering::Relaxed);
        let more = if before >= ENDED { 1 } else { in_steps(before + 1) - in_steps(before) };
        if more == 0 {
            return;
        }
        let mut text = ::std::string::String::new();
        if before == 0 && !STARTED.swap(true, Ordering::Relaxed) {
            text.push_str("start\\n");
        }
        add(&mut text, mark, more);
        write(&text);
    }
    fn add(text: &mut ::std::string::String, mark: usize, more: u64) {
        if more == 1 {
            text.push_str(&::std::format!("{}\\n", mark + %d));
        } else {
            text.push_str(&::std::format!("{}+{}\\n", mark + %d, more));
        }
    }
    pub fn end() {
        if !FINISHED.swap(true, Ordering::Relaxed) && STARTED.load(Ordering::Relaxed) {
            let mut text = ::std::string::String::new();
            for mark in 0..HITS.len() {
                let hits = HITS[mark].swap(ENDED, Ordering::Relaxed);
                if hits < ENDED && hits > in_steps(hits) {
                    add(&mut text, mark, hits - in_steps(hits));
                }
            }
            text.push_str("end\\n");
            write(&text);
        }%s
    }
    pub struct End;
    impl Drop for End {
        fn drop(&mut self) {
            end();
        }
    }
    fn write(text: &str) {
        let written = match ::std::fs::OpenOptions::new().append(true).open("%s") {
            Ok(mut file) => file.write_all(text.as_bytes()).is_ok(),
            Err(_) => false,
        };
        if !written {
            ::std::eprintln!("cargo rattle coverage: a line that ran could not be recorded");
        }
    }
}
""" % (_COVER_MODULE, count, count, base, base,
       "".join("\n        ::%s::%s::end();" % (crate, _COVER_MODULE) for crate in below), name)


def _module_files(root, name, marks, files):
    """The files of the "mod x;"s in the file "name": names in "files" ("/" between folders)."""
    folder, _, file = name.rpartition("/")
    stem = file.rpartition(".")[0]
    own = folder if name == root or stem == "mod" else "/".join(filter(None, (folder, stem)))
    for inside, module, path in marks.modules:
        if path is not None:
            tried = [posixpath.normpath("/".join(filter(None, (own if inside else folder,)
                                                        + inside + (path,))))]
        else:
            base = "/".join(filter(None, (own,) + inside + (module,)))
            tried = [base + end for end in (".rt", ".rs", "/mod.rt", "/mod.rs")]
        yield from [t for t in tried if t in files][:1]

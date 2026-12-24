# Making a failing program small

`shrink.py` takes a program on which a command fails, and leaves out what it can for as long as the command fails in the same way. It suits a compiler error that shouldn't be there, a panic of the compiler, or a program that behaves differently with Rattle and with rustc.

```sh
python3 rattle/tools/shrink/shrink.py big.rt --output small.rt -- rattle build {}
```

- **The command** gets the path of a smaller copy in place of `{}`, or at its end. The file itself never changes.
- **The same way** means the same exit status, and only error lines that the first run had too, without their places in the file. So a program that now fails for another reason isn't accepted. If the first run has no such line, the status alone decides.
- **`--says TEXT`** asks for that text in the output instead, for a message that changes as the program gets smaller.
- **`--seconds N`** ends the search after that time, an hour unless it is given. What was found until then is the result.

It first leaves out what stands in brackets, then runs of lines, and then does the same with single tokens. It knows no grammar, so many of its attempts don't compile. They cost a run each and are never the result. A type error planted in 363 lines came back as 10 lines after 647 runs of the compiler, in under four minutes.

For a difference that the nightly random programs report, the command is `rattle/tests/random/compare.py` with `--program {}`. How the outputs differ changes as the program gets smaller, so add `--says "with rustc"`.

Its tests run with `python3 -B -m unittest discover -s rattle/tools/shrink`.

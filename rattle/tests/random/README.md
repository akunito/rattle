# Random programs

`random_program` prints a random program of two crates, for testing the front end.

Names come from small pools, so that modules, imports, impls and variables compete for them, and every function, constant and impl logs a number of its own. The generator knows nothing of scopes, types or moves, so most lines of a new program are wrong. Blanking the lines that the compiler refuses, until it accepts the rest, gives a program that runs.

Such a program has no floats, threads, linear types, contracts or lifetime parameters. Given one of the topics in `src/topics/`, the generator instead prints many small cases in the Rust dialect, which build on `support.rt`. A `// twin:` comment gives its line's spelling for another compiler.

## Rattle against rustc

`compare.py PACKAGE` prints the cases of each topic, and builds them with rustc and with Rattle, as it is and at `-O3`. PACKAGE is what `stack/rattle-std.sh` makes. It blanks the lines that one of them refuses until all accept the same text, then runs each case and compares the output and how it ends. Which lines are refused is not compared, only counted. The programs are built without proofs, since they are in the Rust dialect.

A case at which Rattle ends without an error that names a line counts as a difference too. So does one at which its build doesn't end. A panic and a trap are the same end, since Rattle's arithmetic traps without a message. A case that prints something else when rustc's program runs twice is left out, and so is one that fills its stack or doesn't end.

```
bash stack/rattle-std.sh rattle/build/rattle rattle PACKAGE
python3 -B rattle/tests/random/compare.py PACKAGE --topic numbers --seed 7 --keep FOLDER
python3 -B rattle/tests/random/compare.py PACKAGE --program FOLDER/numbers-7-12.rs
```

The second line gives the same programs for the same seed, and keeps the source of each case that differs. The third runs one of those again. The workflow `random-programs` does this every night with new seeds. `test_compare.py` tests it with mistakes planted in a stand-in for the compiler.

The topic `foreign` runs only with `--topic foreign`. Rattle links a call of foreign code only into an image, which a C compiler makes, and `compare.py` doesn't make one yet, so each of its cases counts as a difference.

rustc's version matters: an older one drops the captures of some closures in another order. The workflow names the one that it takes.

## The sample

`sample/` holds one pruned program and its log. Don't regenerate the log with the compiler that it tests.

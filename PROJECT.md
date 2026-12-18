# Project format

Project commands read `phc.toml` from current directory:

```toml
[project]
name = "app"
entry = "src/main.php"
sources = ["src/lib.php"]

[[test]]
name = "smoke"
entry = "tests/smoke.php"
sources = ["tests/helpers.php"]
```

`entry` is compiled first and `sources` are support files. Each `[[test]]`
entry is compiled and run independently by `phc test`; project support files
are included for tests too.

Commands:

* `phc init [directory]` creates a manifest and `src/main.php`.
* `phc build [--release]` writes `target/debug/<name>` (or `target/release`).
* `phc run [--release] [arguments...]` builds and runs project entry.
* `phc test` builds and runs every test entry.
* `phc check` compiles without producing a binary.
* `phc fmt` removes trailing whitespace and enforces final newlines.

Build cache keys include manifest inputs, source contents, compiler version,
QBE selection/content, and C compiler selection/content. Outputs are installed
through temporary files, so failed builds cannot replace existing binaries.
The release option selects the output directory. It does not currently enable
a separate native optimization level.

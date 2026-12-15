# phc

`phc` is a hobby compiler for a small, strictly typed subset of PHP. The
compiler is written in Rust and uses QBE to generate native code.

## Build

Install Rust, [QBE](https://c9x.me/compile/), and a C compiler, then run:

```sh
cargo build --release
```

QBE and the C compiler must be on `PATH`. Set `PHC_QBE` to use a QBE binary at
a different path.

## Compile and run

```sh
./target/release/phc examples/add.php -o add
./add
```

The example writes `42` with no trailing newline, following PHP's `echo`
behavior. Inspect the generated QBE IL with:

```sh
./target/release/phc --emit-qbe examples/add.php
```

## Supported language

- `int`, `bool`, `string`, and `void` function types
- Required parameter and return types
- Locals whose type is inferred from their first assignment and fixed afterward
- Integer arithmetic with `+`, `-`, `*`, and `/`
- Integer comparisons with `==`, `!=`, `<`, `<=`, `>`, and `>=`
- Boolean negation with `!`
- Functions and positional calls
- `if` / `else`, `return`, and `echo` with one or more expressions
- PHP open and close tags, line comments, block comments, and string literals

The compiler rejects implicit conversions, use before assignment, mismatched
assignments, non-boolean `if` conditions, and calls or returns with the wrong
types. `echo` supports integers, booleans, and strings.

This is an initial subset. It does not implement arrays, loops, classes,
interpolation, namespaces, or the broader PHP runtime. String literals are
UTF-8 and NUL bytes are not supported.

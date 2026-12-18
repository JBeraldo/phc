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

## Implementation

The Rust compiler emits QBE IL, which QBE lowers to assembly. `cc` acts as the
linker driver to produce a native binary; generated programs use libc only and
do not include a custom C runtime.

Strings are represented by a pointer and byte length; arrays by a pointer,
length, and capacity. Objects use fixed layouts and direct method dispatch.
The checker annotates the syntax tree with expression types and numeric call
targets. The backend emits direct calls and reference counting in QBE.
Assignments release replaced values, and function exits release local references.
String literals are static. Scalar-only object fields prevent reference cycles.
Array literals allocate their backing storage once.

Run `cargo test` with QBE and `cc` installed to exercise native binaries.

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

Other examples:

```sh
./target/release/phc examples/typed.php -o typed
./target/release/phc examples/loops.php -o loops
./target/release/phc examples/arrays.php -o arrays
./target/release/phc examples/interpolation.php -o interpolation
./target/release/phc examples/namespaces.php -o namespaces
./target/release/phc examples/classes.php -o classes
./target/release/phc examples/products.php -o products
```

## Supported language

- `int`, `bool`, `string`, and `void` function types
- Required parameter and return types
- Locals whose type is inferred from their first assignment and fixed afterward
- Integer arithmetic with `+`, `-`, `*`, and `/`, plus `+=` on locals. Division truncates toward zero and reports zero divisors and signed division overflow
- Integer comparisons with `==`, `!=`, `<`, `<=`, `>`, and `>=`
- Boolean negation with `!`
- Functions and positional calls
- `if` / `else`, `while`, `break`, `continue`, `return`, and `echo` with one
  or more expressions
- Semicolon-style namespaces and qualified function and class names
- Classes with typed scalar properties, methods, object construction, and
  property access; `__construct` may omit its return annotation
- Homogeneous `array<int>`, `array<bool>`, `array<string>`, and `array<Product>` values, indexed
  reads and writes, and append with `$items[]`
- Variable interpolation in double-quoted strings (`$name` and `{$name}`)
- PHP open and close tags, line comments, block comments, and string literals

The compiler rejects implicit conversions, use before assignment, mismatched
assignments, non-boolean `if` conditions, and calls or returns with the wrong
types. `echo` supports integers, booleans, and strings.

Functions cannot read or modify script-level variables implicitly. The subset
rejects `global`, `$GLOBALS`, and PHP superglobals such as `$_GET` and `$_POST`.
Pass request data and shared state through typed parameters or explicitly passed
objects instead.

Arrays are homogeneous and mutable; assigning or passing an array shares the
same underlying value. Empty array literals cannot infer an element type, so they are rejected.
`count($items)` reads the length. `foreach ($items as $item)` evaluates the
array once and visits its initial index range. Replacements are visible and
appends do not extend the iteration. Indexed reads and writes
require an existing index; out-of-range access terminates the program.

Constructors must initialize all properties before returning or exposing `$this`.
Promoted `public readonly` constructor parameters initialize immutable properties.
Class properties support `int`, `bool`, and `string`. This subset has no
inheritance, static members, or broader PHP object model. Interpolation accepts
scalar local variables only; it does not support expressions or property access
inside the string. Boolean interpolation follows PHP's scalar string form:
`true` becomes `"1"` and `false` becomes `""`.

This is an initial subset, not the PHP runtime. It does not implement implicit
conversions or general PHP features such as inheritance, imports, or dynamic
values. String literals are UTF-8 and NUL bytes are not supported.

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
targets. Constant folding and dead-code elimination precede lowering into
a typed control-flow graph with interned local symbols and types. QBE generation
uses that graph for direct calls, branches, and reference counting. Simple
non-escaping objects with scalar fields can use stack storage.
Assignments release replaced values, and function exits release local references.
String literals are static. The type checker rejects cyclic object layouts, including cycles through collections.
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

## Projects

Use `phc init` to start a project, then `phc check`, `phc run`, `phc test`,
`phc fmt`, or `phc build --release`. See [PROJECT.md](PROJECT.md) for the
manifest, multi-file builds, and incremental caching.

## Supported language

Read the [language guide](LANGUAGE.md) for runnable examples and type rules.

- Typed parameters and returns, inferred locals, nullable types and `??`
- Integer arithmetic, modulo, comparisons, compound assignments and local increments
- String concatenation, interpolation, byte equality and boolean short-circuiting
- `if`, `elseif`, `match`, `for`, `foreach`, `while`, `break`, `continue`, and `return`
- Constants, namespaces and `use` imports for types, functions and constants
- Classes, promoted readonly properties, enums and statically resolved interfaces
- Explicit generic functions and classes, nested arrays, string-keyed maps and `Result<T,E>`

The compiler rejects implicit conversions, use before assignment, mismatched
assignments, non-boolean `if` conditions, and calls or returns with the wrong
types. `echo` supports integers, booleans, and strings.

Functions cannot read or modify script-level variables implicitly. The subset
rejects `global`, `$GLOBALS`, and PHP superglobals such as `$_GET` and `$_POST`.
Pass request data and shared state through typed parameters or explicitly passed
objects instead.

Arrays are homogeneous and mutable; assigning or passing an array shares the
same underlying value. Empty array literals need an element type from context, such as a typed function parameter.
`count($items)` reads the length. `foreach ($items as $item)` evaluates the
array once and visits its initial index range. Replacements are visible and
appends do not extend the iteration. Indexed reads and writes
require an existing index; out-of-range access terminates the program.

Constructors must initialize all properties before returning or exposing `$this`.
Promoted `public readonly` constructor parameters initialize immutable properties.
Properties can hold scalars, objects, enums or collections. This subset has no
inheritance, static members, or broader PHP object model. Interpolation accepts
scalar local variables only; it does not support expressions or property access
inside the string. Boolean interpolation follows PHP's scalar string form:
`true` becomes `"1"` and `false` becomes `""`.

This is an initial subset, not the PHP runtime. It does not implement implicit
conversions or general PHP features such as inheritance, reflection, or dynamic
values. String literals are UTF-8 and NUL bytes are not supported.

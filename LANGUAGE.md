# The phc language

phc compiles a strictly typed subset of PHP to native programs. This guide
introduces the language through small programs. See the [build instructions](README.md#build)
for prerequisites and the [project format](PROJECT.md) for multi-file builds.

## Your first program

Save this as `total.php`.

```php
<?php
function total(array<int> $prices): int {
    $sum = 0;
    foreach ($prices as $price) {
        $sum += $price;
    }
    return $sum;
}

$prices = [12, 8];
$prices[] = 5;
echo "Total = ", total($prices);
```

From the repository root, run `cargo run -- total.php -o total`, then
`./total`. The program prints `Total = 25`. Each iteration adds one price
to the running sum. The append adds a third price before the call.

## Variables and functions

The first assignment fixes a local variable's type. In the example, `0`
makes `$sum` an `int`. Assigning `"0"` to it later is a compile error.
Assign a value before reading a variable.

Declare each parameter's type before its name and the return type after
the closing parenthesis. Use `void` for a function that returns no value.
Arguments are positional. The compiler checks argument and return types
without converting between integers, booleans, and strings.

Functions have their own scope. Pass script variables as arguments.
`global`, `$GLOBALS`, and superglobals such as `$_GET` are unavailable.
Use `const LIMIT = 3;` to give a constant value a name.

## Expressions and control flow

- Integers are signed 64-bit values. Addition, subtraction, multiplication
  and negation wrap on overflow. Division truncates toward zero. A nonzero
  remainder has the dividend's sign. Dividing or taking a remainder by zero
  stops the program. For the minimum integer and `-1`, division stops the
  program and the remainder is zero. An evaluated arithmetic error in a
  constant initializer is a compile error.
- Ordering operators (`<`, `<=`, `>`, `>=`) require integers. Both `==` and
  `===` compare compatible values without coercion. Both `!=` and `!==`
  negate that comparison. Strings compare by bytes. Objects, arrays and
  maps compare by identity, so two separate arrays with the same contents
  compare unequal. Only `null` compares equal to `null`.
- Conditions require a `bool`. Negate with `!`. The operators `&&` and `||`
  skip the right operand when the left operand determines the result.
- Branch with `if`, `elseif`, and `else`. Loop with `while`, `for`, or
  `foreach`. Use `continue` to skip to the next iteration and `break` to exit.

Arguments and ordinary binary operands evaluate from left to right.
`match` evaluates its subject once and tests patterns in source order.
Only the first matching arm's value executes. A required `default` arm
runs when no pattern matches. The checker validates even skipped branches
of `match`, `&&`, `||` and `??`.

```php
<?php
function label(?int $quantity): string {
    return match ($quantity ?? 0) {
        0 => "empty",
        1 => "one item",
        default => "many items",
    };
}

echo label(null), " / ", label(2);
```

This prints `empty / many items`. A leading `?` allows `null` alongside the
declared type, as in `?int`, `?bool`, and `?string`. The operator `??`
evaluates its fallback only for `null`. A value of `false` stays `false`.

## Strings and output

Use `.` to join strings. Double quotes allow scalar locals inside a string,
as in `"Hello, $name"` or `"{$count} items"`. Assign a property or expression
to a local before interpolating it. Interpolation renders `true` as `1` and
`false` as an empty string. Literals use UTF-8 and cannot contain NUL bytes.

`echo` accepts comma-separated integers, strings, and booleans. It adds
neither spaces nor a final newline.

## Arrays and shared mutation

An array holds one element type. For example, `[12, 8]` infers
`array<int>`. An empty literal needs a type from context. In the first
program, `total([])` works because the parameter supplies `array<int>`.

```php
<?php
$items = [10, 20];
$alias = $items;
$alias[0] = 30;
$alias[] = 40;
echo $items[0], " / ", count($items);
```

This prints `30 / 3`. Assignment and function calls share the array.
Indexes start at zero. Both reads and replacements require an existing
index. An out-of-range access stops the program. Use `[]` to append.

`foreach` evaluates the array once and visits its original index range.
Replacing a future element changes what the loop will read. Appending
elements leaves the number of iterations unchanged.

## Classes and named types

Construct objects with `new` and access fields and methods with `->`.
You can chain field access, method calls and indexing directly on returned
values, as in `products()[0]->price`.
A constructor must initialize all properties before returning or exposing
`$this`. It may omit its return annotation. A promoted `public readonly`
parameter declares and initializes a property that cannot be reassigned.

```php
<?php
class Product {
    function __construct(public readonly int $price) {}
}

$product = new Product(25);
echo $product->price;
```

Explore these examples for more ways to organize code.

- [Classes](examples/classes.php) shows how to update state through methods.
- [Interfaces](examples/interfaces.php) shows a function accepting an object
  through an interface implemented by its class.
- [Generics](examples/generics.php) uses explicit type arguments in
  `id<int>(1)` and `new Box<int>(2)`.
- [Namespaces](examples/namespaces.php) declares a namespace with
  `namespace Demo\Math;`.

## Collections and enums

[The collections example](examples/collections.php) combines a unit enum,
object properties, a nested array, and a map. Enum cases have a distinct
type and support equality and matching. Arrays and maps share storage across
assignments. A map uses string keys and one value type, such as
`map<string,int>`. Lookups use a linear search. Assigning an existing key
replaces its value. Reading a missing key stops the program. To change a
nested collection, assign it to a local and update that local.

Object properties may contain other objects and collections. A cycle in
the declared ownership graph is a compile error, even through nullable
fields. This keeps reference counting deterministic.

## Generics and errors

Declare type parameters on namespace-level functions and classes. Methods
can use the enclosing class's parameters. A method cannot declare its own.
Supply explicit type arguments at each use, including recursive calls.
The parser checks every template's syntax. The compiler checks the body
against each concrete set of type arguments when the template is used.

Names inside a template use the namespace and imports at its declaration.
Type arguments use those at the call site. For example, after
`use Lib\Box as Wrap;`, `new Wrap<Item>($x)` uses the caller's `Item`.
`use function` aliases also work with generic functions. Each distinct
declaration and concrete argument list produces one specialization, reused
across files, aliases and recursive calls. A compilation can create up to
256 specializations, including built-in result types.

An interface requires exactly one implementing class after specialization.
Two distinct specializations implementing the same interface are ambiguous.
Methods must match the declared parameter and return types. An interface
reference exposes only its declared methods.

```php
<?php
function divide(int $a, int $b): Result<int,string> {
    if ($b == 0) {
        return err<int,string>("zero divisor");
    }
    return ok<int,string>($a / $b);
}

$result = divide(84, 2);
if ($result->ok) {
    echo $result->value ?? 0;
} else {
    echo $result->error ?? "unknown error";
}
```

The built-in result has readonly fields `ok`, `value`, and `error`. The
inactive payload is null. Both type arguments must be non-nullable.
Construct results with `ok<T,E>` or `err<T,E>`. Their payload must match
the corresponding type argument. The same pair of types denotes the same
result across namespaces. The generic names `Result`, `ok` and `err` are
reserved. Handle errors explicitly before using the value.

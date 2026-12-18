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

- Integer arithmetic supports `+`, `-`, `*`, `/`, and `%`. Division truncates
  toward zero. Division by zero and signed division overflow stop the program.
- Compare integers with `==`, `!=`, `<`, `<=`, `>`, or `>=`. Use `===` and
  `!==` for strict equality and inequality, including on strings.
- Conditions require a `bool`. Negate with `!`. The operators `&&` and `||`
  skip the right operand when the left operand determines the result.
- Branch with `if`, `elseif`, and `else`. Loop with `while`, `for`, or
  `foreach`. Use `continue` to skip to the next iteration and `break` to exit.

Use `match` to choose a value. Include a `default` arm even when you expect
the other arms to cover every input.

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

The compiler generates concrete functions and classes for explicit type
arguments. Use up to 256 specializations per compilation. Keep templates
and their uses in one namespace. Interface dispatch resolves to a single
implementing class per interface at compile time.
Generic declarations are supported at namespace scope. Generic methods are
not supported. The compiler checks template syntax when it reads a declaration
and checks types when it specializes the template.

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
inactive payload is null. Construct results with `ok<T,E>` or `err<T,E>`.
Their payload must match the corresponding type argument. Handle errors
explicitly before using the value.

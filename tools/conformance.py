"""Seeded differential checks for phc, using PHP for shared scalar semantics."""

import argparse
import random
import subprocess
import tempfile
from pathlib import Path


def integer(rng, depth):
    if not depth or rng.randrange(4) == 0:
        return rng.choice(("$x", "$y", str(rng.randint(0, 9))))
    left = integer(rng, depth - 1)
    op = rng.choice(("+", "-", "*", "%", "??", "match"))
    if op == "%":
        return f"({left} % {rng.randint(1, 11)})"
    if op == "??":
        return f"($optional ?? {left})"
    right = integer(rng, depth - 1)
    if op == "match":
        return f"match ($x < $y) {{ true => {left}, default => {right} }}"
    return f"({left} {op} {right})"


def program(rng, size):
    common = """<?php
function maybe(int $x):?int { if ($x < 0) {return null;} return $x; }
"""
    native = [common, """
class Cell<T> { function __construct(public readonly T $data){} }
function id<T>(T $x):T {return $x;}
function unwrap<T>(Result<T,string> $r, T $fallback):T {
    return $r->value ?? $fallback;
}
"""]
    reference = [common]
    for i in range(size):
        # Depth three and small leaves keep PHP integer arithmetic in range.
        x, y = rng.randint(-8, 8), rng.randint(-8, 8)
        a, b = integer(rng, 3), integer(rng, 3)
        cmp = rng.choice(("===", "!==", "<", "<=", ">", ">="))
        logic = rng.choice(("&&", "||"))
        start = f"""
function sample{i}(int $x, int $y):void {{
    $optional = maybe($x);
    $a = {a};
    $b = {b};
    $flag = ($a {cmp} $b) {logic} ($optional !== null);
    $s = "v=$a/$b/$flag";
"""
        end = f"""
    echo $s, "|", $n, "|", $flag, "\\n";
}}
sample{i}({x}, {y});
"""
        ty, left, right = rng.choice((
            ("int", "$a", "$b"),
            ("string", "$s", '"fallback $x"'),
            ("bool", "$a > $b", "$x === $y"),
        ))
        native.append(start + f"""
    $cell = new Cell<array<{ty}>>(id<array<{ty}>>([{left}, {right}]));
    $r = match ($flag) {{
        true => ok<{ty},string>($cell->data[0]),
        default => err<{ty},string>($s),
    }};
    $n = unwrap<{ty}>($r, $cell->data[1]);
""" + end)
        reference.append(start + f"    $n = $flag ? ({left}) : ({right});" + end)
    return "\n".join(native), "\n".join(reference)


def run(command, expected=0):
    result = subprocess.run(command, capture_output=True, timeout=30)
    if result.returncode != expected or (expected == 0 and result.stderr):
        raise RuntimeError(f"{command}: exit {result.returncode}, {result.stderr!r}")
    if expected and (result.stdout or not result.stderr.startswith(b"phc: ")):
        raise RuntimeError(f"missing diagnostic: {result.stderr!r}")
    return result.stdout


def check(seed, compiler, folder):
    rng = random.Random(seed)
    source, oracle = program(rng, 12)
    main, php, exe = folder / "case.php", folder / "oracle.php", folder / "case"
    main.write_text(source)
    php.write_text(oracle)
    run([compiler, main, "-o", exe])
    got = run([exe])
    expected = run(["php", "-n", php])
    if got != expected:
        raise AssertionError(f"expected {expected!r}, got {got!r}")

    # Keep the lexer, parser and type errors independent of each other.
    ty = rng.choice(("int", "bool", "string"))
    wrong = rng.choice([value for name, value in (
        ("int", str(rng.randint(0, 1000))), ("bool", "true"), ("string", "'s'")
    ) if name != ty])
    for _ in range(rng.randrange(4)):
        ty, wrong = f"array<{ty}>", f"[{wrong}]"
    for bad in (
        rng.choice(("echo @;", "echo 'broken;", "/*", "echo 0xG;")),
        rng.choice(("f<int>(;", "class C<T { }", "echo [1,;", "function f<T>(T $x):T{return +;}")),
        f"f<{ty}>({wrong});",
    ):
        main.write_text("<?php function f<T>(T $v):T{return $v;}\n" + bad)
        run([compiler, "--emit-qbe", main], expected=1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=Path("target/release/phc"))
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--rounds", type=int, default=10)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    with tempfile.TemporaryDirectory() as directory:
        for seed in range(args.seed, args.seed + args.rounds):
            try:
                check(seed, args.compiler.resolve(), Path(directory))
            except Exception:
                print(f"Reproduce with --seed {seed} --rounds 1", flush=True)
                raise
    print(f"Passed {12 * args.rounds} differential cases and {3 * args.rounds} rejection checks")


if __name__ == "__main__":
    main()

<?php

const LIMIT = 3;

function nullable_int(?int $value): ?int {
    return $value;
}

function nullable_bool(?bool $value): ?bool {
    return $value;
}

function nullable_string(?string $value): ?string {
    return $value;
}

function count_items(array<int> $items): int {
    return count($items);
}

function classify(int $value): string {
    return match ($value) {
        1 => "one",
        2 => "two",
        default => "other",
    };
}

$first = "hello";
$second = "world";
echo "concat=", $first . " " . $second, "; ";
echo "equality=", match ($first === "hello" && true === true && "x" !== "y") { true => "yes", default => "no" }, "; ";

$short = false && (1 / 0 == 0);
$short = $short || true;
echo "short=", match ($short) { true => "yes", default => "no" }, "; ";
echo "modulo=", 10 % 3, "; ";

$updates = 5;
$updates += 2;
$updates *= 2;
$updates -= 6;
$updates++;
$updates--;
echo "updates=", $updates, "; ";

$loop = 0;
for ($i = 0; $i < 6; $i++) {
    if ($i == 2) {
        continue;
    } elseif ($i == 5) {
        break;
    }
    $loop += $i;
}
echo "loop=", $loop, "; ";

echo "match=", classify(2), "; ";
$nullable_number = nullable_int(7);
$nullable_flag = nullable_bool(false);
$nullable_text = nullable_string("phc");
echo "nullable=", ($nullable_number ?? 0), "/", match ($nullable_flag ?? true) {true => "true", default => "false"}, "/", ($nullable_text ?? ""), "; ";

$fallback = null ?? "fallback";
echo "coalesce=", $fallback, "; ";
echo "const=", LIMIT, "; ";
echo "empty=", count_items([]);

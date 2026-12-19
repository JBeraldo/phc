<?php
class Cell<T> {
    function __construct(public readonly T $value) {}
}

function pick<T>(array<Cell<T>> $items, bool $first): Result<Cell<T>,string> {
    foreach ($items as $item) {
        if ($first) {
            return ok<Cell<T>,string>($item);
        }
    }
    return err<Cell<T>,string>("missing");
}

$items = [new Cell<string>("initial")];
$alias = $items;
$map = ["key" => $items];
for ($i = 0; $i < 500; $i++) {
    $alias[0] = new Cell<string>("item $i");
    $saved = pick<string>($map["key"], $i % 2 == 0);
    $items[0] = new Cell<string>("fallback $i");
    $kept = $saved->value ?? $items[0];
    $map["key"] = $alias;
    if ($i >= 498) {
        echo $kept->value, "/";
    }
}

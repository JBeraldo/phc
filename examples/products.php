<?php

class Product {
    public function __construct(public readonly string $name, public readonly int $price) {}
}

function total(array<Product> $items): int {
    $sum = 0;
    foreach ($items as $item) {
        $sum += $item->price;
    }
    return $sum;
}

$products = [new Product("Book", 30), new Product("Pen", 12)];
echo "Total: ", total($products);

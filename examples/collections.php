<?php
enum Status { case Ready; case Sold; }

class Product {
    public function __construct(public readonly string $name, public readonly Status $status) {}
}

class Shelf {
    public function __construct(public readonly Product $item, public readonly array<array<int>> $prices) {}
}

function describe(Status $status): string {
    return match ($status) {
        Status::Ready => "available",
        default => "sold",
    };
}

function lookup(map<string,int> $data): int {
    return $data["cost"];
}

$shelf = new Shelf(new Product("book", Status::Ready), [[42]]);
$data = ["cost" => 1];
$data["cost"] = $shelf->prices[0][0];
echo $shelf->item->name, " ", describe($shelf->item->status), " ", lookup($data);

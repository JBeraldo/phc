<?php

function id<T>(T $value): T {
    return $value;
}

class Box<T> {
    public T $value;

    function __construct(T $value) {
        $this->value = $value;
    }
}

$number = id<int>(1);
$box = id<Box<int>>(new Box<int>(2));
$items = [1, 2];
$arrayBox = new Box<array<int>>($items);
$ok = ok<int, string>($number);
$error = err<int, string>("failed");

echo $box->value, " ", $arrayBox->value[0], " ", $ok->value ?? 0, " ", $error->error ?? "";

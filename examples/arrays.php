<?php

function total(array<int> $items): int {
    $sum = 0;
    $i = 0;
    while ($i < 4) {
        $sum = $sum + $items[$i];
        $i = $i + 1;
    }
    return $sum;
}

$values = [2, 3, 4];
$values[] = 5;
$values[1] = 6;
echo total($values);

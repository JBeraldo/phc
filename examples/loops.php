<?php

$i = 0;
$total = 0;

while ($i < 10) {
    $i = $i + 1;
    if ($i == 3) {
        continue;
    }
    if ($i == 7) {
        break;
    }
    $total = $total + $i;
}

echo $total;

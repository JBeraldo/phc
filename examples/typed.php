<?php

function is_positive(int $value): bool {
    return $value > 0;
}

function report(bool $ok, string $label): void {
    if ($ok) {
        echo $label, "yes";
    } else {
        echo $label, "no";
    }
}

$ok = is_positive(1);
echo "positive=", $ok, "; ";
report($ok, "result=");

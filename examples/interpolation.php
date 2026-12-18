<?php

function greeting(string $name, int $count): string {
    return "Hello, $name. You have $count messages.";
}

echo greeting("Ada", 3);

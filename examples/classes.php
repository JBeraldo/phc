<?php

namespace Demo\Counters;

class Counter {
    public string $label;
    public int $value;

    public function __construct(string $label, int $start) {
        $this->label = $label;
        $this->value = $start;
    }

    public function increment(): void {
        $this->value = $this->value + 1;
    }

    public function summary(): string {
        $label = $this->label;
        $value = $this->value;
        return "$label: $value";
    }
}

$counter = new Counter("items", 0);
while ($counter->value < 3) {
    $counter->increment();
}

echo $counter->summary();

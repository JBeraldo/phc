<?php

interface Name
{
    public function value(int $x): int;
}

class A implements Name
{
    public function value(int $x): int
    {
        return $x;
    }
}

function use_name(Name $value): int
{
    return $value->value(7);
}

echo use_name(new A());

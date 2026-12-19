use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn interface_names_and_contracts_are_checked() {
    let dir = TestDir::new();
    let valid = dir.path("interface-valid.php");
    fs::write(
        &valid,
        r#"<?php
namespace A; interface I {public function get():int;}
class Impl implements I {function get():int{return 7;} function secret():int{return 9;}}
namespace B; use A\I; use A\Impl;
function read(I $value):int{return $value->get();} echo read(new Impl());
"#,
    )
    .unwrap();
    let output = compile_and_run(&dir, &valid, "interface-valid");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"7");
    for (name, source) in [
        (
            "unrelated",
            r#"<?php namespace A; interface I {public function get():int;} class Impl implements I {function get():int{return 1;}} namespace B; use A\I; class Impl {function get():int{return 2;}} function read(I $x):int{return $x->get();} echo read(new Impl());"#,
        ),
        (
            "contract",
            r#"<?php interface I {public function get():int;} class Impl implements I {function get():int{return 1;} function secret():int{return 2;}} function read(I $x):int{return $x->secret();} echo read(new Impl());"#,
        ),
        (
            "signature-namespaces",
            r#"<?php namespace A; class X {} interface I {public function f(X $x):int;} namespace B; class X {} use A\I; class C implements I {function f(X $x):int{return 1;}}"#,
        ),
    ] {
        let path = dir.path(&format!("{name}.php"));
        fs::write(&path, source).unwrap();
        let output = phc().arg("--emit-qbe").arg(path).output().unwrap();
        assert!(!output.status.success(), "{name}: {output:?}");
    }
}

#[test]
fn constants_short_circuit_after_type_checking() {
    let dir = TestDir::new();
    let path = dir.path("short-constant.php");
    fs::write(
        &path,
        "<?php const YES = true || (1 / 0 == 0); const NO = false && (1 / 0 == 0); echo YES, NO;",
    )
    .unwrap();
    let output = compile_and_run(&dir, &path, "short-constant");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"1");
    fs::write(&path, "<?php const BAD = true || 42; echo BAD;").unwrap();
    assert!(
        !phc()
            .arg("--emit-qbe")
            .arg(&path)
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn result_construction_requires_active_payload() {
    let dir = TestDir::new();
    let path = dir.path("bad-result.php");
    for source in [
        "<?php $r = ok<int,string>(null);",
        "<?php function f(?int $x):Result<int,string>{return ok<int,string>($x);}",
        "<?php $r = new Result<int,string>(true,1,\"error\");",
        "<?php $r = new \\Result<int,string>(true,1,\"error\");",
    ] {
        fs::write(&path, source).unwrap();
        let output = phc().arg("--emit-qbe").arg(&path).output().unwrap();
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn result_specializations_follow_their_namespace() {
    let dir = TestDir::new();
    let path = dir.path("result-namespaces.php");
    fs::write(
        &path,
        r#"<?php
namespace A; function first():Result<int,string>{return ok<int,string>(7);}
namespace B; function second():Result<int,string>{return ok<int,string>(8);}
$a=\A\first(); $b=second(); echo $a->value ?? 0, $b->value ?? 0;
"#,
    )
    .unwrap();
    let output = compile_and_run(&dir, &path, "result-namespaces");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"78");
}

#[test]
fn invalid_generic_syntax_is_rejected_even_when_unused() {
    let dir = TestDir::new();
    let path = dir.path("bad-generic.php");
    for source in [
        "<?php function f<T>(T $x):T{return +;} echo 1;",
        "<?php function f<T>():int{return 1;} echo f<1+2>();",
        "<?php function f<T>():int{return 1;} echo f<Missing>();",
        "<?php class A { function f<T>(T $x):T{return $x;} } echo f<int>(1);",
    ] {
        fs::write(&path, source).unwrap();
        let output = phc().arg("--emit-qbe").arg(&path).output().unwrap();
        assert!(!output.status.success(), "accepted {source}");
    }
}

#[test]
fn generic_arguments_respect_type_case_and_constant_names() {
    let dir = TestDir::new();
    let path = dir.path("generic-cases.php");
    fs::write(
        &path,
        "<?php const T=7; function f<T>(T $x):int{echo 0,T;return T;} echo f<INT>(1),f<int>(2);",
    )
    .unwrap();
    let output = compile_and_run(&dir, &path, "generic-cases");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"077077");
}

#[test]
fn nested_generic_types_expand_inside_collections_and_results() {
    let dir = TestDir::new();
    let path = dir.path("nested-generics.php");
    fs::write(
        &path,
        r#"<?php
class Box<T>{function __construct(public readonly T $value){}}
function read(array<Box<Box<int>>> $xs):int{return $xs[0]->value->value;}
function get(?Box<int> $item):int{$value=$item ?? new Box<int>(0); return $value->value;}
$outer=new Box<Box<int>>(new Box<int>(7));
$result=ok<Box<int>,string>(new Box<int>(8));
echo read([$outer]), get($result->value);
"#,
    )
    .unwrap();
    let output = compile_and_run(&dir, &path, "nested-generics");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"78");
}

#[test]
fn generic_specialization_preserves_property_names_and_imports() {
    let dir = TestDir::new();
    let path = dir.path("generic-context.php");
    fs::write(
        &path,
        r#"<?php
namespace Lib; function a():int{return 1;} function b():int{return 2;}
namespace Demo; use function Lib\a as f;
class Pair {function __construct(public readonly int $T, public readonly int $int){}}
function read<T>(Pair $p):T {echo f(); return $p->T;}
echo read<int>(new Pair(3,4));
namespace Demo; use function Lib\b as f;
"#,
    )
    .unwrap();
    let output = compile_and_run(&dir, &path, "generic-context");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"13");
}

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock before Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "phc-native-{}-{nonce}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).expect("create test directory");
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn phc() -> Command {
    Command::new(env!("CARGO_BIN_EXE_phc"))
}

fn compile_and_run(dir: &TestDir, source: &Path, name: &str) -> Output {
    let binary = dir.path(name);
    let compile = phc()
        .arg(source)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("run phc");
    assert!(
        compile.status.success(),
        "compilation failed for {}:\n{}",
        source.display(),
        String::from_utf8_lossy(&compile.stderr)
    );
    Command::new(&binary).output().expect("run native binary")
}

#[test]
fn all_examples_compile_and_run_natively() {
    let cases = [
        ("generics.php", "2 1 1 failed"),
        ("add.php", "42"),
        ("collections.php", "book available 42"),
        ("interfaces.php", "7"),
        ("products.php", "Total: 42"),
        ("arrays.php", "17"),
        ("classes.php", "items: 3"),
        ("interpolation.php", "Hello, Ada. You have 3 messages."),
        ("loops.php", "18"),
        ("namespaces.php", "42"),
        ("typed.php", "positive=1; result=yes"),
        (
            "phase2.php",
            "concat=hello world; equality=yes; short=yes; modulo=1; updates=8; loop=8; match=two; nullable=7/false/phc; coalesce=fallback; const=3; empty=0",
        ),
    ];
    let dir = TestDir::new();

    for (name, expected) in cases {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples")
            .join(name);
        let output = compile_and_run(&dir, &source, name);
        assert!(
            output.status.success(),
            "{name} exited unsuccessfully: {}",
            output.status
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "unexpected output for {name}"
        );
        assert!(output.stderr.is_empty(), "unexpected stderr for {name}");
    }
}

#[test]
fn invalid_types_are_rejected() {
    let cases = [
        "<?php class A {function __construct(public readonly int $n){}} $a=new A(1); $a->n=2;",
        "<?php function f(array<Missing> $xs): void {}",
        "<?php foreach (42 as $x) {echo $x;}",
        "<?php enum A {case X;} enum B {case X;} function f(A $a):void{} f(B::X);",
        "<?php class Node {function __construct(public readonly ?Node $next){}}",
        "<?php class Unknown implements Missing {}",
        "<?php $x=['a'=>1]; $x[0]=2;",
        "<?php function f(?int $x):string{return $x ?? 'bad';}",
        "<?php $value = 1; $value = true;",
        "<?php function take(int $value): int { return $value; } echo take(true);",
        "<?php function invalid(): int { return true; }",
    ];
    let dir = TestDir::new();

    for (index, source) in cases.iter().enumerate() {
        let source_path = dir.path(&format!("negative-{index}.php"));
        fs::write(&source_path, source).expect("write negative source");
        let output = phc()
            .arg("--emit-qbe")
            .arg(&source_path)
            .output()
            .expect("run phc");
        assert!(!output.status.success(), "invalid types compiled: {source}");
    }
}

#[test]
fn phase2_invalid_constructs_are_rejected() {
    let cases = [
        (
            "match expressions require a default arm",
            "<?php $value = match (1) { 1 => \"one\" };",
        ),
        (
            "null cannot be passed to a non-nullable parameter",
            "<?php function take(int $value): int { return $value; } echo take(null);",
        ),
        (
            "nullable return cannot be used as a non-nullable return",
            "<?php function invalid(): int { return null; }",
        ),
        (
            "nullable boolean parameter rejects integers",
            "<?php function take(?bool $value): ?bool { return $value; } echo take(1);",
        ),
        (
            "nullable string return rejects integers",
            "<?php function invalid(): ?string { return 1; }",
        ),
    ];
    let dir = TestDir::new();

    for (index, (description, source)) in cases.iter().enumerate() {
        let source_path = dir.path(&format!("phase2-negative-{index}.php"));
        fs::write(&source_path, source).expect("write negative source");
        let output = phc()
            .arg("--emit-qbe")
            .arg(&source_path)
            .output()
            .expect("run phc");
        assert!(
            !output.status.success(),
            "{description} unexpectedly compiled:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn bounds_failure_is_reported_by_native_binary() {
    let dir = TestDir::new();
    let source = dir.path("bounds.php");
    fs::write(&source, "<?php $items = [1]; echo $items[1];").expect("write bounds source");
    let output = compile_and_run(&dir, &source, "bounds");
    assert!(
        !output.status.success(),
        "bounds violation unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("array index out of bounds"),
        "missing bounds diagnostic: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn division_by_zero_fails_natively() {
    let dir = TestDir::new();
    let source = dir.path("division-by-zero.php");
    fs::write(&source, "<?php echo 42 / 0;").expect("write division source");
    let output = compile_and_run(&dir, &source, "division-by-zero");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stderr, b"phc: division by zero\n");
    assert!(output.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn output_cannot_replace_source_aliases() {
    let dir = TestDir::new();
    let source = dir.path("source.php");
    let original = "<?php echo 42;";
    fs::write(&source, original).expect("write source");

    for (index, output) in [
        source.clone(),
        dir.path("source-hardlink.php"),
        dir.path("source-symlink.php"),
    ]
    .into_iter()
    .enumerate()
    {
        if index == 1 {
            fs::hard_link(&source, &output).expect("create hard link");
        } else if index == 2 {
            std::os::unix::fs::symlink(&source, &output).expect("create symlink");
        }

        let result = phc()
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .output()
            .expect("run phc");
        assert!(
            !result.status.success(),
            "source alias was accepted: {}",
            output.display()
        );
        assert_eq!(fs::read_to_string(&source).expect("read source"), original);
    }
}

#[test]
fn shared_values_survive_replacement_and_early_returns() {
    let dir = TestDir::new();
    let path = dir.path("refs.php");
    fs::write(
        &path,
        r#"<?php
 class Item { public function __construct(public readonly string $name) {} }
 function first(array<ITEM> $xs): item { foreach ($xs as $x) {return $x;} return $xs[0]; }
 $i=0;
 $xs=[new Item("initial")]; $ys=$xs;
 while ($i<10000) {
    $xs=[new Item("item $i")];
    $ys=$xs;
    $keep=first($xs);
    $ys[0]=new Item("other");
    $xs[]=$keep;
    $i+=1;
 }
 foreach ($ys as $v) {if ($i==10000) {$i+=1;continue;} echo $v->name;}
 echo " ",count($xs);
 "#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "refs");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"item 9999 2");
}

#[test]
fn division_overflow_is_diagnosed() {
    let dir = TestDir::new();
    let path = dir.path("overflow.php");
    fs::write(&path, "<?php echo (-9223372036854775807 - 1) / -1;").unwrap();
    let out = compile_and_run(&dir, &path, "overflow");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"phc: integer division overflow\n");
}

#[test]
fn lazy_branches_and_nullable_ownership() {
    let dir = TestDir::new();
    let path = dir.path("lazy.php");
    fs::write(
        &path,
        r#"<?php
 const TOTAL=BASE*2;
 const BASE=21;
 function nope(): int { return 1 / 0; }
 function num(?int $x): ?int {return $x;}
 function label(?string $x): ?string {return $x;}
 function emptyList():array<int>{return [];}
 $xs=emptyList();
 $xs[]=42;
 echo count($xs);
 $xs=[];
 echo count($xs);
 echo num(0) ?? nope(),num(null) ?? num(7) ?? nope();
 echo label(null) ?? ("hello" . "!");
 echo match ("a"."b") {"xx","ab"=>TOTAL,default=>nope()};
 echo true || nope() == 1, false && nope() == 1;
 echo num(0) !== null, num(null) === null;
 echo (-9223372036854775807 - 1) % -1;
 "#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "lazy");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "1007hello!421110");
}

// Count live allocations in the generated module without changing production IL.
// realloc only grows existing non-null array buffers.
#[test]
fn balanced_heap_and_stack_allocation() {
    let dir = TestDir::new();
    let path = dir.path("alloc.php");
    fs::write(
        &path,
        r#"<?php
 class Point {function __construct(public readonly int $x){}}
 function point(int $x):int {$p=new Point($x);return $p->x;}
 function maybe(?int $x):?int{return $x;}
 for($i=0;$i<1000;$i++){
   $s="item $i";
   $m=[$s=>$s];
   $m["item $i"]="new $i";
   $v=$m[$s];
   $a=[$s];
   $a[]=$s . "!";
   $x=maybe($i) ?? 0;
 }
 echo point(42);
 "#,
    )
    .unwrap();
    let output = phc().arg("--emit-qbe").arg(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let il = String::from_utf8(output.stdout).unwrap();
    assert!(
        !il.split("function l $phc_fn_1")
            .nth(1)
            .unwrap()
            .split('}')
            .next()
            .unwrap()
            .contains("$calloc")
    );
    let mut il = il
        .replace("call $calloc(", "call $tracked_alloc(")
        .replace("call $free(", "call $tracked_free(")
        .replace(
            "    ret 0\n",
            "    %live =l loadl $balance\n    %bad =w cnel %live, 0\n    ret %bad\n",
        );
    il.push_str(
        r#"
data $balance = { l 0 }
function l $tracked_alloc(l %n, l %size) {
@start
    %a =l loadl $balance
    %b =l add %a, 1
    storel %b, $balance
    %p =l call $calloc(l %n, l %size)
    ret %p
}
function $tracked_free(l %p) {
@start
    %a =l loadl $balance
    %b =l sub %a, 1
    storel %b, $balance
    call $free(l %p)
    ret
}
"#,
    );
    let file = dir.path("test.ssa");
    fs::write(&file, il).unwrap();
    let asm = dir.path("test.s");
    let exe = dir.path("test");
    assert!(
        Command::new(std::env::var("PHC_QBE").unwrap_or_else(|_| "qbe".into()))
            .arg("-o")
            .arg(&asm)
            .arg(file)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("cc")
            .arg("-o")
            .arg(&exe)
            .arg(asm)
            .status()
            .unwrap()
            .success()
    );
    let out = Command::new(exe).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"42");
}

#[test]
fn result_and_generic_calls() {
    let dir = TestDir::new();
    let path = dir.path("result.php");
    fs::write(
        &path,
        r#"<?php
 function id<T>(T $value):T{return $value;}
 function divide(int $n,int $d):Result<int,string>{
    if ($d==0){return err<int,string>("zero");}
    return ok<int,string>(id<int>($n/$d));
 }
 $good=divide(84,2);
 $bad=divide(1,0);
 echo $good->ok, $good->value ?? 0, $bad->error ?? "";
 "#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "result");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"142zero");
}

#[test]
fn dynamic_map_growth_replacement_and_missing_keys() {
    let dir = TestDir::new();
    let path = dir.path("map.php");
    fs::write(
        &path,
        r#"<?php
 function emptyMap():map<string,string>{return [];}
 $m=emptyMap();
 for($i=0;$i<30;$i++){ $m["key $i"]="item $i"; }
 for($i=0;$i<30;$i++){ $m["key $i"]="other $i"; }
 echo count($m), $m["key 21"];
 echo $m["absent"];
 "#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "map");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(out.stdout, b"30other 21");
    assert_eq!(out.stderr, b"phc: map key not found\n");
}

#[test]
fn nullable_collection_layout_and_match_inference() {
    let dir = TestDir::new();
    let path = dir.path("nullable.php");
    fs::write(
        &path,
        r#"<?php
 function second(?array<bool> $bits):bool {
     $values=$bits ?? [false,false];
     return $values[1];
 }
 $maybe=match(1){1=>0,default=>null};
 echo second([false,true]),second(null),$maybe ?? 99;
 "#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "nullable");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"10");
}

#[test]
fn generic_aliases_and_same_named_templates_keep_distinct_identities() {
    let dir = TestDir::new();
    let path = dir.path("identity.php");
    fs::write(
        &path,
        r#"<?php
namespace Library;
class Box<T> { function __construct(public readonly T $value){} }
function id<T>(T $value):T{return $value;}
function id__int(int $value):int{return 99;}
namespace A;
class Item {function value():int{return 1;}}
use Library\Box as Wrap;
use function Library\id as grab;
function read<T>(T $x):int{return $x->value();}
$x = new Wrap<Item>(grab<Item>(new Item()));
echo read<Item>($x->value), grab<int>(3), \Library\id__int(4);
namespace B;
class Item {function value():int{return 2;}}
use Library\Box as Wrap;
use function Library\id as grab;
function read<T>(T $x):int{return 10+$x->value();}
$y = new Wrap<Item>(grab<Item>(new Item()));
echo read<Item>($y->value), \A\read<Item>($y->value);
"#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "identity");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"1399122");
}

#[test]
fn specialized_interfaces_results_and_recursive_calls() {
    let dir = TestDir::new();
    let path = dir.path("combined.php");
    fs::write(
        &path,
        r#"<?php
interface Show { public function get():string; }
class Box<T> implements Show {
    function __construct(public readonly T $value){}
    function get():T{return $this->value;}
}
function first<A,B>(A $a,B $b):A{return $a;}
function repeat<T>(T $v,int $n):T{
    if($n==0){return $v;}
    return repeat<T>($v,$n-1);
}
function render(Show $v):string{return $v->get();}
function choose<K,V>(map<K,V> $xs):V{return $xs["x"];}
$i=7;
$b=new Box<string>("item $i");
$r=ok<Show,string>(first<Show,int>(repeat<Show>($b,5),0));
echo render($r->value ?? $b),choose<string,int>(["x"=>8]);
"#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "combined");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"item 78");
}

#[test]
fn specialized_values_survive_aliases_and_repeated_replacement() {
    let dir = TestDir::new();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs/ownership.php");
    let out = compile_and_run(&dir, &path, "ownership");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"item 498/fallback 499/");
    assert!(out.stderr.is_empty());
}

#[test]
fn integer_boundaries_and_reference_identity() {
    let dir = TestDir::new();
    let path = dir.path("semantics.php");
    fs::write(
        &path,
        r#"<?php
const MAX = 9223372036854775807;
const MIN = MAX + 1;
function arithmetic(int $x, int $y):void {
    echo $x+1, "/", $y/-3, "/", $y%3, "/", ($x+1)%-1, "/";
}
arithmetic(MAX, -7);
echo MIN, "/";
class C {}
$c = new C();
$a = [1];
$m = ["key"=>2];
$alias = $a;
echo $c === $c, $c !== new C(), $alias == $a, $a != [1], $m !== ["key"=>2];
"#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "semantics");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        out.stdout,
        b"-9223372036854775808/2/-1/0/-9223372036854775808/11111"
    );
}

#[test]
fn type_parameters_in_constructors_and_enum_cases() {
    let dir = TestDir::new();
    let path = dir.path("factory.php");
    fs::write(
        &path,
        r#"<?php
enum Color {case Red; case Blue;}
class Item {function value():int{return 7;}}
function make<T>():T{return new T();}
function red<T>():T{return T::Red;}
echo make<Item>()->value(), red<Color>() === Color::Red;
"#,
    )
    .unwrap();
    let out = compile_and_run(&dir, &path, "factory");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"71");
}

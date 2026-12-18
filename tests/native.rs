use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock before Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("phc-native-{}-{nonce}", std::process::id()));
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
        ("add.php", "42"),
        ("products.php", "Total: 42"),
        ("arrays.php", "17"),
        ("classes.php", "items: 3"),
        ("interpolation.php", "Hello, Ada. You have 3 messages."),
        ("loops.php", "18"),
        ("namespaces.php", "42"),
        ("typed.php", "positive=1; result=yes"),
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

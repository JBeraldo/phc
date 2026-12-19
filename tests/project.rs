use std::{fs, process::Command};
#[test]
fn build_refuses_to_overwrite_test_source() {
    let root = std::env::temp_dir().join(format!(
        "phc-source-safety-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(root.join("main.php"), "<?php echo 1;").unwrap();
    let source = root.join("target/debug/app");
    fs::write(&source, "<?php echo 2;").unwrap();
    fs::write(
        root.join("phc.toml"),
        "[project]\nname=\"app\"\nentry=\"main.php\"\n[[test]]\nentry=\"target/debug/app\"\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_phc"))
        .arg("build")
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(fs::read_to_string(source).unwrap(), "<?php echo 2;");
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn project_lifecycle() {
    let root = std::env::temp_dir().join(format!(
        "phc-project-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let run = |cmd: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_phc"))
            .arg(cmd)
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{cmd}: {out:?}");
        out.stdout
    };
    run("init");
    fs::write(
        root.join("phc.toml"),
        r#"[project]
name = "demo"
entry = "src/main.php"
sources = ["src/lib.php"]
[[test]]
entry = "test.php"
"#,
    )
    .unwrap();
    fs::write(
        root.join("src/main.php"),
        r"<?php namespace App; use function Lib\answer as value; echo value();  ",
    )
    .unwrap();
    fs::write(
        root.join("test.php"),
        r"<?php if (\Lib\answer()!=42){echo 1/0;}",
    )
    .unwrap();
    let lib = root.join("src/lib.php");
    fs::write(
        &lib,
        "<?php namespace Lib; function answer():int{return 42;}",
    )
    .unwrap();
    run("check");
    run("fmt");
    run("build");
    let exe = root.join("target/debug/demo");
    let modified = fs::metadata(&exe).unwrap().modified().unwrap();
    assert_eq!(run("run"), b"42");
    assert_eq!(fs::metadata(&exe).unwrap().modified().unwrap(), modified);
    fs::write(&exe, b"replaced executable").unwrap();
    assert_eq!(run("run"), b"42");
    run("test");
    fs::write(
        &lib,
        "<?php namespace Lib; function answer():int{return 43;}",
    )
    .unwrap();
    assert_eq!(run("run"), b"43");
    fs::write(
        &lib,
        "<?php namespace Lib;\nfunction answer():int{return false;}",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_phc"))
        .arg("build")
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("lib.php:2:"),
        "{out:?}"
    );
    assert_eq!(Command::new(exe).output().unwrap().stdout, b"43");
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn formatter_preserves_symbolic_links() {
    let root = std::env::temp_dir().join(format!(
        "phc-fmt-link-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("main.php"), "<?php echo 1;  ").unwrap();
    std::os::unix::fs::symlink("main.php", root.join("link.php")).unwrap();
    fs::write(root.join("phc.toml"), "[project]\nentry=\"link.php\"\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_phc"))
        .arg("fmt")
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(root.join("link.php").is_symlink());
    assert_eq!(
        fs::read_to_string(root.join("main.php")).unwrap(),
        "<?php echo 1;\n"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn generic_declarations_and_arguments_resolve_in_their_own_files() {
    let root = std::env::temp_dir().join(format!(
        "phc-templates-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("phc.toml"),
        "[project]\nname=\"app\"\nentry=\"main.php\"\nsources=[\"lib.php\"]\n",
    )
    .unwrap();
    fs::write(
        root.join("main.php"),
        r"<?php namespace App;
use Lib\Box as Wrap;
use function Lib\wrap as create;
class Item {function get():int{return 2;}}
function read(Result<Wrap<Item>,string> $r):int{
    $box=$r->value ?? new Wrap<Item>(new Item());
    return $box->item->get();
}
echo read(create<Item>(new Item()));
",
    )
    .unwrap();
    let lib = root.join("lib.php");
    let source = r"<?php namespace Lib;
class Item {function get():int{return 1;}}
class Box<T>{function __construct(public readonly T $item){}}
function wrap<T>(T $value):Result<Box<T>,string>{
    echo (new Item())->get();
    return ok<Box<T>,string>(new Box<T>($value));
}";
    fs::write(&lib, source).unwrap();
    let run = |cmd: &str| {
        Command::new(env!("CARGO_BIN_EXE_phc"))
            .arg(cmd)
            .current_dir(&root)
            .output()
            .unwrap()
    };
    let out = run("run");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"12");
    fs::write(
        &lib,
        source.replace("new Box<T>($value)", "new Box<T>(false)"),
    )
    .unwrap();
    let out = run("check");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("lib.php:6:"),
        "{out:?}"
    );
    fs::remove_dir_all(root).unwrap();
}

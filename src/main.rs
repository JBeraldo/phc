mod ast;
mod check;
mod constants;
mod escape;
mod generics;
mod hir;
mod interfaces;
mod lexer;
mod optimize;
mod parser;
mod project;
mod qbe;
use check::check_program;
use lexer::Lexer;
use parser::Parser;
use qbe::generate_qbe;
use std::env;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let path = env::temp_dir().join(format!("phc-{}-{nonce}", std::process::id()));
        fs::create_dir(&path)
            .map_err(|error| format!("could not create temporary directory: {error}"))?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn compile_to_binary(output_path: &Path, qbe_path: &str, il: &str) -> Result<(), String> {
    let temp = TempDir::new()?;
    let il_path = temp.0.join("module.ssa");
    let asm_path = temp.0.join("module.s");
    fs::write(&il_path, il)
        .map_err(|error| format!("could not write temporary QBE input: {error}"))?;

    let qbe = Command::new(qbe_path)
        .arg("-o")
        .arg(&asm_path)
        .arg(&il_path)
        .output()
        .map_err(|error| format!("could not run QBE ('{qbe_path}'): {error}"))?;
    if !qbe.status.success() {
        return Err(format!(
            "QBE failed:\n{}",
            String::from_utf8_lossy(&qbe.stderr)
        ));
    }

    let cc = Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .arg("-o")
        .arg(output_path)
        .arg(&asm_path)
        .output()
        .map_err(|error| format!("could not run the C compiler 'cc': {error}"))?;
    if !cc.status.success() {
        return Err(format!(
            "C compiler failed:\n{}",
            String::from_utf8_lossy(&cc.stderr)
        ));
    }
    Ok(())
}

fn canonical_path_for_comparison(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return fs::canonicalize(path)
            .map_err(|error| format!("could not resolve '{}': {error}", path.display()));
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| format!("output path '{}' has no file name", path.display()))?;
    Ok(fs::canonicalize(parent)
        .map_err(|error| format!("could not resolve '{}': {error}", parent.display()))?
        .join(name))
}

fn refuse_source_overwrite(source_path: &Path, output_path: &Path) -> Result<(), String> {
    let source_canonical = fs::canonicalize(source_path)
        .map_err(|error| format!("could not resolve '{}': {error}", source_path.display()))?;
    let output_canonical = canonical_path_for_comparison(output_path)?;
    let same_path = source_canonical == output_canonical;

    #[cfg(unix)]
    let same_file = {
        let source_metadata = fs::metadata(source_path)
            .map_err(|error| format!("could not inspect '{}': {error}", source_path.display()))?;
        let output_metadata = fs::metadata(output_path).ok();
        output_metadata.is_some_and(|metadata| {
            metadata.dev() == source_metadata.dev() && metadata.ino() == source_metadata.ino()
        })
    };

    #[cfg(not(unix))]
    let same_file = false;

    if same_path || same_file {
        return Err(format!(
            "refusing to overwrite source '{}' with output '{}'",
            source_path.display(),
            output_path.display()
        ));
    }
    Ok(())
}

fn compile_source(source: &str) -> Result<String, String> {
    let tokens = Lexer::new(source).tokenize()?;
    compile_tokens(tokens)
}

fn compile_files(paths: &[PathBuf]) -> Result<String, String> {
    let mut units = Vec::new();
    let mut tokens = Vec::new();
    let mut offset = 0;
    for path in paths {
        let source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut file = Lexer::new(&source)
            .tokenize()
            .map_err(|e| diagnostic(path, &source, &e))?;
        if !tokens.is_empty() {
            tokens.pop();
            for kind in [
                lexer::TokenKind::Ident("namespace".into()),
                lexer::TokenKind::Semicolon,
            ] {
                tokens.push(lexer::Token {
                    kind,
                    line: offset + 1,
                    column: 1,
                });
            }
        }
        for t in &mut file {
            t.line += offset;
        }
        tokens.extend(file);
        let lines = source.split('\n').count();
        units.push((offset, path, source));
        offset += lines;
    }
    if units.is_empty() {
        return Err("no input files".into());
    }
    compile_tokens(tokens).map_err(|e| {
        if let Some((n, rest)) = e.split_once(':')
            && let Ok(n) = n.parse::<usize>()
            && let Some((start, path, source)) = units.iter().rev().find(|(start, _, _)| *start < n)
        {
            return diagnostic(path, source, &format!("{}:{rest}", n - start));
        }
        e
    })
}
fn compile_tokens(tokens: Vec<lexer::Token>) -> Result<String, String> {
    let mut program = Parser::new(tokens).parse_program()?;
    generics::specialize(&mut program)?;
    interfaces::resolve(&mut program)?;
    constants::resolve(&mut program)?;
    let check::CheckedProgram {
        function_locals,
        classes,
        main_locals,
        ..
    } = check_program(&program)?;
    optimize::optimize(&mut program);
    let checked = check::CheckedProgram {
        program: &program,
        function_locals,
        classes,
        main_locals,
    };
    generate_qbe(&checked)
}

fn diagnostic(path: &Path, source: &str, error: &str) -> String {
    let message = format!("{}:{error}", path.display());
    let mut parts = error.split(':');
    let Some(line) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
        return message;
    };
    let Some(column) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
        return message;
    };
    let Some(text) = source.lines().nth(line.saturating_sub(1)) else {
        return message;
    };
    let space: String = text
        .chars()
        .take(column.saturating_sub(1))
        .map(|ch| if ch == '\t' { ch } else { ' ' })
        .collect();
    format!("{message}\n  | {text}\n  | {space}^")
}

fn usage() {
    println!(
        "Usage:\n  phc <source.php> [-o output]\n  phc --emit-qbe <source.php>\n  phc init [directory]\n  phc build|run [--release]\n  phc check|test|fmt\n  phc --help"
    );
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty()
        || args
            .first()
            .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        usage();
        return Ok(());
    }
    if project::command(&args)? {
        return Ok(());
    }
    let emit_qbe = args[0] == "--emit-qbe";
    let source_arg = if emit_qbe { args.get(1) } else { args.first() }
        .ok_or_else(|| "missing PHP source file".to_string())?;
    let source_path = PathBuf::from(source_arg);
    let source = fs::read_to_string(&source_path)
        .map_err(|error| format!("could not read '{}': {error}", source_path.display()))?;
    let il = compile_source(&source).map_err(|error| diagnostic(&source_path, &source, &error))?;
    if emit_qbe {
        print!("{il}");
        return Ok(());
    }

    let mut output_path = PathBuf::from("a.out");
    let mut index = 1;
    while index < args.len() {
        if args[index] == "-o" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "expected a path after -o".to_string())?;
            output_path = PathBuf::from(value);
        } else {
            return Err(format!("unknown argument '{}'", args[index]));
        }
        index += 1;
    }
    refuse_source_overwrite(&source_path, &output_path)?;
    let qbe_path = env::var("PHC_QBE").unwrap_or_else(|_| "qbe".into());
    compile_to_binary(&output_path, &qbe_path, &il)?;
    println!("built {}", output_path.display());
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("phc: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::compile_source;

    #[test]
    fn incomplete_and_mutated_programs_return_output_or_a_diagnostic() {
        // Exercise partial edits at every source boundary, including in strings
        // and type applications. A change can still produce a valid program.
        for source in [
            include_str!("../examples/generics.php"),
            include_str!("../examples/interfaces.php"),
            include_str!("../tests/programs/ownership.php"),
        ] {
            for (pos, ch) in source.char_indices() {
                let prefix = &source[..pos];
                let deleted = format!("{prefix}{}", &source[pos + ch.len_utf8()..]);
                for input in [prefix, &deleted] {
                    match compile_source(input) {
                        Ok(il) => assert!(il.contains("$main("), "{input}"),
                        Err(message) => assert!(!message.is_empty(), "{input}"),
                    }
                }
            }
        }
    }

    #[test]
    fn script_variables_are_not_visible_inside_functions() {
        let error =
            compile_source("<?php $secret = 42; function read_secret(): int { return $secret; }")
                .unwrap_err();
        assert!(error.contains("used before assignment"));
    }

    #[test]
    fn global_statement_is_rejected_with_guidance() {
        let error =
            compile_source("<?php function read_secret(): int { global $secret; return 42; }")
                .unwrap_err();
        assert!(error.contains("global variables are not supported"));
        assert!(error.contains("pass values explicitly"));
    }

    #[test]
    fn php_superglobals_are_rejected() {
        for name in [
            "GLOBALS", "_SERVER", "_GET", "_POST", "_FILES", "_COOKIE", "_SESSION", "_REQUEST",
            "_ENV",
        ] {
            let source = format!("<?php echo ${name};");
            let error = compile_source(&source).unwrap_err();
            assert!(
                error.contains("PHP superglobal"),
                "expected ${name} to be rejected, got: {error}"
            );
        }
    }

    #[test]
    fn superglobals_are_rejected_in_interpolation_too() {
        let error = compile_source("<?php echo \"query: $_GET\";").unwrap_err();
        assert!(error.contains("PHP superglobal"));
    }

    #[test]
    fn explicit_parameters_are_supported() {
        let qbe = compile_source(
            "<?php function echo_value(int $value): int { return $value; } echo echo_value(42);",
        )
        .unwrap();
        assert!(qbe.contains("function l $phc_fn_0(l %arg0)"));
    }
}

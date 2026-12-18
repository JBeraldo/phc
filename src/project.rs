//! Project-mode commands.
//!
//! This module deliberately uses no manifest crate.  `phc.toml` is intentionally
//! small, and keeping its parser here makes project mode usable in bootstrap
//! builds too.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const MANIFEST: &str = "phc.toml";
const CACHE_VERSION: &str = "phc-project-cache-v1";

#[derive(Clone, Debug, Default)]
struct TestEntry {
    name: String,
    entry: PathBuf,
    sources: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default)]
struct Project {
    name: String,
    entry: PathBuf,
    sources: Vec<PathBuf>,
    tests: Vec<TestEntry>,
}

/// Dispatch a project command. `args` does not contain the executable name.
pub(crate) fn command(args: &[String]) -> Result<bool, String> {
    let Some(name) = args.first().map(String::as_str) else {
        return Ok(false);
    };
    match name {
        "init" => {
            init(args.get(1).map(Path::new))?;
            Ok(true)
        }
        "build" => {
            let project = load_project()?;
            let (profile, consumed) = profile(&args[1..])?;
            if consumed != args.len() - 1 {
                return Err(format!("unknown project option '{}'", args[1 + consumed]));
            }
            build(&project, profile)?;
            Ok(true)
        }
        "run" => {
            let project = load_project()?;
            let (profile, option_count) = profile(&args[1..])?;
            let binary = build(&project, profile)?;
            run_binary(&binary, &args[1 + option_count..])?;
            Ok(true)
        }
        "test" => {
            let project = load_project()?;
            test_project(&project)?;
            Ok(true)
        }
        "check" => {
            let project = load_project()?;
            check(&project)?;
            Ok(true)
        }
        "fmt" => {
            let project = load_project()?;
            fmt(&project)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn profile(args: &[String]) -> Result<(&'static str, usize), String> {
    let mut selected = "debug";
    let mut consumed = 0;
    for arg in args {
        match arg.as_str() {
            "--release" => {
                selected = "release";
                consumed += 1;
            }
            _ => break,
        }
    }
    Ok((selected, consumed))
}

fn init(path: Option<&Path>) -> Result<(), String> {
    let root = path.unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(root.join("src"))
        .map_err(|e| format!("could not create '{}': {e}", root.display()))?;
    let manifest = root.join(MANIFEST);
    if manifest.exists() {
        return Err(format!("'{}' already exists", manifest.display()));
    }
    fs::write(
        &manifest,
        "[project]\nname = \"app\"\nentry = \"src/main.php\"\nsources = []\n\n# Add independent test entries with [[test]] blocks.\n",
    )
    .map_err(|e| format!("could not write '{}': {e}", manifest.display()))?;
    let entry = root.join("src/main.php");
    if !entry.exists() {
        fs::write(&entry, "<?php echo 0;\n")
            .map_err(|e| format!("could not write '{}': {e}", entry.display()))?;
    }
    Ok(())
}

fn load_project() -> Result<Project, String> {
    let root = env::current_dir().map_err(|e| format!("could not find current directory: {e}"))?;
    let path = root.join(MANIFEST);
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("could not read '{}': {e}", path.display()))?;
    parse_manifest(&root, &text)
}

fn parse_manifest(root: &Path, text: &str) -> Result<Project, String> {
    let mut project = Project::default();
    let mut section = String::new();
    let mut current_test: Option<TestEntry> = None;
    let mut test_number = 0;

    for (line_number, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == "[[test]]" {
            if let Some(test) = current_test.take() {
                project.tests.push(test);
            }
            test_number += 1;
            current_test = Some(TestEntry {
                name: format!("test-{test_number}"),
                ..TestEntry::default()
            });
            section = "test".into();
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("invalid manifest line {}", line_number + 1));
        };
        let key = key.trim();
        let value = value.trim();
        match (section.as_str(), key) {
            ("project", "name") | ("package", "name") | ("", "name") => {
                project.name = string_value(value)?
            }
            ("project", "entry") | ("", "entry") => {
                project.entry = PathBuf::from(string_value(value)?)
            }
            ("package", "entry") => project.entry = PathBuf::from(string_value(value)?),
            ("project", "sources") | ("package", "sources") | ("", "sources") => {
                project.sources = paths_value(value)?
            }
            ("test", "name") => current_test_mut(&mut current_test)?.name = string_value(value)?,
            ("test", "entry") => {
                current_test_mut(&mut current_test)?.entry = PathBuf::from(string_value(value)?)
            }
            ("test", "sources") => {
                current_test_mut(&mut current_test)?.sources = paths_value(value)?
            }
            _ => {
                return Err(format!(
                    "unknown manifest key '{key}' on line {}",
                    line_number + 1
                ));
            }
        }
    }
    if let Some(test) = current_test {
        project.tests.push(test);
    }
    if project.name.is_empty() {
        project.name = "app".into();
    }
    validate_output_name(&project.name)?;
    if project.entry.as_os_str().is_empty() {
        return Err("manifest is missing project.entry".into());
    }
    project.entry = root.join(project.entry);
    project.sources = project.sources.into_iter().map(|p| root.join(p)).collect();
    for test in &mut project.tests {
        if test.entry.as_os_str().is_empty() {
            return Err(format!("test '{}' is missing entry", test.name));
        }
        validate_output_name(&test.name)?;
        test.entry = root.join(&test.entry);
        test.sources = test.sources.iter().map(|p| root.join(p)).collect();
    }
    Ok(project)
}

fn validate_output_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(format!("invalid output name '{name}'"));
    }
    Ok(())
}

fn current_test_mut(test: &mut Option<TestEntry>) -> Result<&mut TestEntry, String> {
    test.as_mut()
        .ok_or_else(|| "test keys require a [[test]] block".into())
}

fn string_value(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return Err(format!("expected quoted string, got '{value}'"));
    }
    Ok(value[1..value.len() - 1]
        .replace("\\\"", "\"")
        .replace("\\\\", "\\"))
}

fn paths_value(value: &str) -> Result<Vec<PathBuf>, String> {
    let value = value.trim();
    if value == "[]" {
        return Ok(Vec::new());
    }
    if !value.starts_with('[') || !value.ends_with(']') {
        return Err(format!("expected string array, got '{value}'"));
    }
    value[1..value.len() - 1]
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| string_value(s.trim()).map(PathBuf::from))
        .collect()
}

fn source_paths(entry: &Path, sources: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::with_capacity(sources.len() + 1);
    paths.push(entry.to_path_buf());
    paths.extend(sources.iter().cloned());
    for path in &paths {
        if !path.is_file() {
            return Err(format!("source '{}' does not exist", path.display()));
        }
    }
    Ok(paths)
}

fn check(project: &Project) -> Result<(), String> {
    let paths = source_paths(&project.entry, &project.sources)?;
    crate::compile_files(&paths).map(|_| ())
}

fn build(project: &Project, profile: &str) -> Result<PathBuf, String> {
    let paths = source_paths(&project.entry, &project.sources)?;
    let root = env::current_dir().map_err(|e| e.to_string())?;
    let output = root.join("target").join(profile).join(&project.name);
    build_paths(&root, &output, &paths, project)
}

fn build_paths(
    root: &Path,
    output: &Path,
    paths: &[PathBuf],
    project: &Project,
) -> Result<PathBuf, String> {
    let qbe = env::var("PHC_QBE").unwrap_or_else(|_| "qbe".into());
    let key = cache_key(root, paths, &qbe)?;
    let cache = output.with_file_name(format!(
        ".{}.phc-cache",
        output.file_name().unwrap().to_string_lossy()
    ));
    fs::create_dir_all(output.parent().unwrap()).map_err(|e| e.to_string())?;
    let all_sources = std::iter::once(&project.entry)
        .chain(project.sources.iter())
        .chain(
            project
                .tests
                .iter()
                .flat_map(|test| std::iter::once(&test.entry).chain(test.sources.iter())),
        );
    for source in all_sources.filter(|path| path.exists()) {
        crate::refuse_source_overwrite(source, output)?;
        crate::refuse_source_overwrite(source, &cache)?;
    }
    let manifest = root.join(MANIFEST);
    crate::refuse_source_overwrite(&manifest, output)?;
    crate::refuse_source_overwrite(&manifest, &cache)?;
    let cached = fs::read_to_string(&cache).ok();
    if output.is_file() && cached.as_deref() == artifact_cache_entry(&key, output).ok().as_deref() {
        return Ok(output.to_path_buf());
    }
    let il = crate::compile_files(paths)?;
    let parent = output
        .parent()
        .ok_or_else(|| "output has no parent".to_string())?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("could not create '{}': {e}", parent.display()))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let temporary = output.with_extension(format!("tmp-{}-{stamp}", std::process::id()));
    let result = crate::compile_to_binary(&temporary, &qbe, &il);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    fs::rename(&temporary, output)
        .map_err(|e| format!("could not install '{}': {e}", output.display()))?;
    atomic_write(&cache, artifact_cache_entry(&key, output)?.as_bytes())?;
    Ok(output.to_path_buf())
}

fn artifact_cache_entry(key: &str, output: &Path) -> Result<String, String> {
    let data =
        fs::read(output).map_err(|e| format!("could not read '{}': {e}", output.display()))?;
    let mut hash = 0xcbf29ce484222325u64;
    feed(&mut hash, &data);
    Ok(format!("{key}:{hash:016x}"))
}

fn cache_key(root: &Path, paths: &[PathBuf], qbe: &str) -> Result<String, String> {
    let mut hash = 0xcbf29ce484222325u64;
    feed(&mut hash, CACHE_VERSION.as_bytes());
    feed(&mut hash, env!("CARGO_PKG_VERSION").as_bytes());
    feed(&mut hash, qbe.as_bytes());
    if let Ok(manifest) = fs::read(root.join(MANIFEST)) {
        feed(&mut hash, &manifest);
    }
    for path in paths {
        feed(
            &mut hash,
            path.strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .as_bytes(),
        );
        feed(
            &mut hash,
            &fs::read(path).map_err(|e| format!("could not read '{}': {e}", path.display()))?,
        );
    }
    let cc = env::var("CC").unwrap_or_else(|_| "cc".into());
    for tool in [
        PathBuf::from(qbe),
        PathBuf::from(cc),
        env::current_exe().map_err(|e| e.to_string())?,
    ] {
        let path = if tool.components().count() > 1 {
            tool
        } else {
            env::split_paths(&env::var_os("PATH").unwrap_or_default())
                .map(|dir| dir.join(&tool))
                .find(|p| p.is_file())
                .unwrap_or(tool)
        };
        feed(&mut hash, path.as_os_str().as_encoded_bytes());
        if let Ok(data) = fs::read(path) {
            feed(&mut hash, &data);
        }
    }
    Ok(format!("{hash:016x}"))
}

fn feed(hash: &mut u64, bytes: &[u8]) {
    *hash ^= bytes.len() as u64;
    *hash = hash.wrapping_mul(0x100000001b3);
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100000001b3);
    }
}

fn run_binary(binary: &Path, args: &[String]) -> Result<(), String> {
    let status = Command::new(binary)
        .args(args)
        .status()
        .map_err(|e| format!("could not run '{}': {e}", binary.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("program exited with {status}"))
    }
}

fn test_project(project: &Project) -> Result<(), String> {
    for test in &project.tests {
        let mut sources = test.sources.clone();
        sources.extend(project.sources.iter().cloned());
        let paths = source_paths(&test.entry, &sources)?;
        let root = env::current_dir().map_err(|e| e.to_string())?;
        let output = root.join("target").join("test").join(&test.name);
        let binary = build_paths(&root, &output, &paths, project)?;
        run_binary(&binary, &[])?;
    }
    Ok(())
}

fn fmt(project: &Project) -> Result<(), String> {
    let mut paths = vec![project.entry.clone()];
    paths.extend(project.sources.iter().cloned());
    for test in &project.tests {
        paths.push(test.entry.clone());
        paths.extend(test.sources.iter().cloned());
    }
    let mut seen = BTreeMap::new();
    for path in paths {
        seen.insert(path, ());
    }
    for original_path in seen.keys() {
        let path = fs::canonicalize(original_path)
            .map_err(|e| format!("could not resolve '{}': {e}", original_path.display()))?;
        let source = fs::read_to_string(&path)
            .map_err(|e| format!("could not read '{}': {e}", path.display()))?;
        let formatted = source
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        if formatted != source {
            let before = crate::lexer::Lexer::new(&source).tokenize()?;
            let after = crate::lexer::Lexer::new(&formatted).tokenize()?;
            if before
                .iter()
                .map(|t| &t.kind)
                .eq(after.iter().map(|t| &t.kind))
            {
                atomic_write(&path, formatted.as_bytes())?;
            }
        }
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let temporary = path.with_file_name(format!(".phc-write-{}", std::process::id()));
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        if let Ok(meta) = fs::metadata(path) {
            f.set_permissions(meta.permissions())?;
        }
        f.write_all(bytes)?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result.map_err(|e: std::io::Error| format!("could not replace '{}': {e}", path.display()))
}

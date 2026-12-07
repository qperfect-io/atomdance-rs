//! atomdance developer tooling.
//!
//! Invoked via the workspace alias: `cargo xtask <subcommand>`.
//!
//! Subcommands:
//!   gen-enums              Regenerate the three language-specific enum
//!                          files from `enums.toml`.
//!   gen-enums --check      Regenerate into a buffer and exit non-zero if the
//!                          committed files differ. Used by CI.
//!
//! See CONTRIBUTING.md for the end-to-end workflow.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod codegen;
mod manifest;

use manifest::Manifest;

/// Paths where generated files live, resolved relative to the atomdance-rs
/// workspace root (the parent of `xtask/`). Missing sibling repos produce
/// a warning, not an error — a minimal Rust-only checkout still works.
struct Targets {
    rust: PathBuf,
    python: Option<PathBuf>,
    julia: Option<PathBuf>,
}

impl Targets {
    fn resolve(workspace_root: &Path) -> Self {
        let parent = workspace_root.parent().unwrap_or(workspace_root);
        let python_root = parent.join("atomdance-python");
        let julia_root = parent.join("atomdance-julia");

        Self {
            rust: workspace_root
                .join("crates/atomdance-scene/src/generated_enums.rs"),
            python: python_root
                .exists()
                .then(|| python_root.join("library/atomdance/_generated_enums.py")),
            julia: julia_root
                .exists()
                .then(|| julia_root.join("AtomDance.jl/src/_generated_enums.jl")),
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => {
            print_help();
            return ExitCode::FAILURE;
        }
    };

    match cmd {
        "gen-enums" => gen_enums(rest),
        "help" | "--help" | "-h" => {
            print_help();
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("xtask: unknown subcommand `{other}`");
            print_help();
            ExitCode::FAILURE
        }
    }
}

fn print_help() {
    eprintln!("atomdance xtask — developer tooling\n");
    eprintln!("USAGE:");
    eprintln!("  cargo xtask <SUBCOMMAND>\n");
    eprintln!("SUBCOMMANDS:");
    eprintln!("  gen-enums           Regenerate enum files from enums.toml.");
    eprintln!("  gen-enums --check   Verify generated files are up to date (CI).");
    eprintln!("  help                Print this message.");
}

fn gen_enums(args: &[String]) -> ExitCode {
    let check = args.iter().any(|a| a == "--check");

    let workspace_root = match workspace_root() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("xtask: {e}");
            return ExitCode::FAILURE;
        }
    };

    let manifest_path = workspace_root.join("enums.toml");
    let manifest = match load_manifest(&manifest_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("xtask: failed to load {}: {e}", manifest_path.display());
            return ExitCode::FAILURE;
        }
    };

    for e in &manifest.enums {
        if let Err(err) = e.validate() {
            eprintln!("xtask: manifest error: {err}");
            return ExitCode::FAILURE;
        }
    }

    let rust_src = codegen::rust(&manifest);
    let python_src = codegen::python(&manifest);
    let julia_src = codegen::julia(&manifest);

    let targets = Targets::resolve(&workspace_root);

    let mut diffs = Vec::new();
    sync_file(&targets.rust, &rust_src, check, &mut diffs);
    if let Some(path) = &targets.python {
        sync_file(path, &python_src, check, &mut diffs);
    } else {
        eprintln!("xtask: atomdance-python sibling not found; skipping Python output.");
    }
    if let Some(path) = &targets.julia {
        sync_file(path, &julia_src, check, &mut diffs);
    } else {
        eprintln!("xtask: atomdance-julia sibling not found; skipping Julia output.");
    }

    if check && !diffs.is_empty() {
        eprintln!(
            "\nxtask gen-enums --check: {} file(s) out of date.\n\
             Run `cargo xtask gen-enums` and commit the result.\n",
            diffs.len()
        );
        for path in &diffs {
            eprintln!("  outdated: {}", path.display());
        }
        return ExitCode::FAILURE;
    }

    if check {
        eprintln!("xtask gen-enums --check: all generated files up to date.");
    } else {
        eprintln!("xtask gen-enums: wrote {} file(s).", written_count(&targets));
    }

    ExitCode::SUCCESS
}

/// Locate the atomdance-rs workspace root by walking up from CARGO_MANIFEST_DIR.
fn workspace_root() -> Result<PathBuf, String> {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // `CARGO_MANIFEST_DIR` for xtask is `atomdance-rs/xtask/`, so the
    // workspace root is its parent.
    here.parent()
        .map(PathBuf::from)
        .ok_or_else(|| "could not resolve workspace root".into())
}

fn load_manifest(path: &Path) -> Result<Manifest, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    toml::from_str(&text).map_err(|e| e.to_string())
}

/// Write `contents` to `path`, or (if `check`) record it in `diffs` when the
/// committed file differs.
fn sync_file(path: &Path, contents: &str, check: bool, diffs: &mut Vec<PathBuf>) {
    if check {
        let existing = fs::read_to_string(path).unwrap_or_default();
        if existing != contents {
            diffs.push(path.to_owned());
        }
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // Write only when different, to preserve mtimes for unchanged files.
    let existing = fs::read_to_string(path).unwrap_or_default();
    if existing == contents {
        return;
    }
    if let Err(e) = fs::write(path, contents) {
        eprintln!("xtask: failed to write {}: {e}", path.display());
    } else {
        eprintln!("xtask: wrote {}", path.display());
    }
}

fn written_count(targets: &Targets) -> usize {
    1 + targets.python.is_some() as usize + targets.julia.is_some() as usize
}

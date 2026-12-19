//! Repository consistency checks for files that live outside the contract
//! source: the pinned toolchain (#240), the generated ABI (#442), the
//! generated TypeScript bindings (#441) and the release docs (#445).
//!
//! These only read files, so they don't link the contract crate and can run
//! on their own with `cargo test --locked --test repo_consistency`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn repo_file(path: &str) -> String {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    fs::read_to_string(&full).unwrap_or_else(|e| panic!("{path} must be readable: {e}"))
}

/// Names of the `pub fn` entrypoints in `lib.rs`'s `impl OurDao` block, the
/// same set `scripts/check-readme-abi.sh` checks the README against.
fn entrypoints() -> Vec<String> {
    let lib = repo_file("contracts/dao/src/lib.rs");
    let mut in_impl = false;
    let mut names = Vec::new();
    for line in lib.lines() {
        if line.starts_with("impl OurDao") {
            in_impl = true;
        } else if in_impl && line.starts_with('}') {
            break;
        } else if in_impl {
            if let Some(rest) = line.trim_start().strip_prefix("pub fn ") {
                let name = rest.split(['(', '<']).next().unwrap();
                names.push(name.to_string());
            }
        }
    }
    assert!(!names.is_empty(), "no entrypoints found in lib.rs");
    names
}

/// The value of `key = "..."` on its own line in a TOML/YAML-ish file.
fn quoted_value(text: &str, key: &str) -> String {
    text.lines()
        .map(str::trim)
        .find_map(|line| {
            let rest = line.strip_prefix(key)?.trim_start();
            let rest = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':'))?;
            Some(rest.trim().trim_matches('"').to_string())
        })
        .unwrap_or_else(|| panic!("`{key}` not found"))
}

// ==================== #240: pinned toolchain ====================

#[test]
fn rust_toolchain_pins_an_exact_version_with_ci_components_and_target() {
    let toolchain = repo_file("rust-toolchain.toml");
    let channel = quoted_value(&toolchain, "channel");
    assert!(
        channel.split('.').count() == 3 && channel.split('.').all(|p| p.parse::<u32>().is_ok()),
        "rust-toolchain.toml must pin an exact x.y.z version, got {channel:?}"
    );
    for component in ["\"rustfmt\"", "\"clippy\""] {
        assert!(
            toolchain.contains(component),
            "missing component {component}"
        );
    }

    let wasm_target = quoted_value(&repo_file(".github/workflows/ci.yml"), "WASM_TARGET");
    assert!(
        toolchain.contains(&format!("\"{wasm_target}\"")),
        "rust-toolchain.toml targets must include ci.yml's WASM_TARGET ({wasm_target})"
    );
}

#[test]
fn docker_and_ci_use_the_pinned_toolchain() {
    let channel = quoted_value(&repo_file("rust-toolchain.toml"), "channel");

    let dockerfile = repo_file("Dockerfile.reproducible");
    assert!(
        dockerfile.contains(&format!("FROM rust:{channel}-")),
        "Dockerfile.reproducible must build on rust:{channel}"
    );

    for workflow in ["ci.yml", "release.yml", "integration.yml"] {
        let text = repo_file(&format!(".github/workflows/{workflow}"));
        assert!(
            !text.contains("# stable"),
            "{workflow} must install the toolchain from rust-toolchain.toml, not `stable`"
        );
        assert!(
            text.contains("rustup toolchain install\n"),
            "{workflow} must run `rustup toolchain install` to read rust-toolchain.toml"
        );
    }
}

// ==================== #442: generated ABI ====================

#[test]
fn committed_abi_lists_every_entrypoint() {
    let abi = repo_file("contract/contract-interface.json");
    for name in entrypoints() {
        assert!(
            abi.contains(&format!("\"name\": \"{name}\"")),
            "contract/contract-interface.json is missing `{name}`; run ./scripts/generate-abi.sh"
        );
    }
    let summary = repo_file("contract/interface-summary.txt");
    assert!(summary.contains("fn initialize("));
}

#[test]
fn readme_links_abi_and_ci_checks_for_drift() {
    assert!(repo_file("README.md").contains("(contract/contract-interface.json)"));
    assert!(repo_file(".github/workflows/ci.yml").contains("./scripts/generate-abi.sh --check"));
}

// ==================== #441: generated TypeScript bindings ====================

#[test]
fn committed_bindings_are_the_generated_client() {
    let client = repo_file("bindings/ts/src/index.ts");
    assert!(
        client.contains("export class Client extends ContractClient"),
        "bindings/ts/src/index.ts must be the generated client, not a stub"
    );
    for name in entrypoints() {
        assert!(
            client.contains(&format!("\n  {name}: (")),
            "bindings/ts is missing `{name}`; run ./scripts/generate-bindings.sh"
        );
    }
    // `private` is reserved in strict-mode TS; the generator's raw output
    // destructures it and fails `tsc` unless generate-bindings.sh patches it.
    assert!(!client.contains("private}: {"));

    let package = repo_file("bindings/ts/package.json");
    assert!(package.contains("\"@stellar/stellar-sdk\""));
    assert!(package.contains("\"name\": \"ourdao-dao\""));
}

#[test]
fn ci_checks_bindings_for_drift() {
    assert!(
        repo_file(".github/workflows/ci.yml").contains("./scripts/generate-bindings.sh --check")
    );
}

// ==================== #445: release docs ====================

#[test]
fn deployments_states_no_tag_and_cross_links_changelog() {
    let deployments = repo_file("DEPLOYMENTS.md");
    assert!(
        !deployments.contains("Initial release candidate"),
        "DEPLOYMENTS.md must not present v1.0.0 as a near-term release candidate"
    );
    let history = deployments
        .split("## Release History")
        .nth(1)
        .expect("DEPLOYMENTS.md has a Release History section");
    assert!(history.contains("No version has been tagged yet"));
    assert!(history.contains("[CHANGELOG.md](CHANGELOG.md)"));

    assert!(
        repo_file("CHANGELOG.md").contains("[DEPLOYMENTS.md](DEPLOYMENTS.md)"),
        "CHANGELOG.md must point readers to DEPLOYMENTS.md for what is deployed"
    );
}

// ==================== #719 / #724: README and MIGRATION.md ====================

#[test]
fn readme_documents_bump_dao_ttl_as_permissionless_maintenance() {
    let readme = repo_file("README.md");
    let section = readme
        .split("### Maintenance")
        .nth(1)
        .expect("README.md needs a `### Maintenance` ABI subsection")
        .split("\n## ")
        .next()
        .unwrap();
    assert!(section.contains("`bump_dao_ttl`"));
    assert!(section.contains("Permissionless"));
    assert!(section.contains("TtlBumped"));
    assert!(readme.contains("| `TtlBumped` | `()` | `bump_dao_ttl` |"));
}

#[test]
fn migration_docs_describe_the_shipped_seed_entrypoints() {
    let migration = repo_file("docs/MIGRATION.md");
    let roadmap = repo_file("README.md");
    let roadmap = roadmap
        .split("## Roadmap")
        .nth(1)
        .unwrap()
        .split("\n## ")
        .next()
        .unwrap();
    assert!(
        !migration.contains("seed_state") && !roadmap.contains("seed_state"),
        "seeding shipped as the seed_* entrypoints; no `seed_state` call exists"
    );
    assert!(!migration.contains("not-yet-implemented"));
    assert!(!migration.contains("design only"));
    let entrypoints = entrypoints();
    for name in [
        "seed_members",
        "seed_stakes",
        "seed_pending_yield",
        "seed_loans",
        "seed_names",
        "seed_docs",
        "lock_seeding",
        "is_seeding_locked",
    ] {
        assert!(
            entrypoints.iter().any(|e| e == name),
            "{name} is not in lib.rs"
        );
        assert!(
            migration.contains(&format!("fn {name}(")),
            "MIGRATION.md is missing `{name}`"
        );
    }
}

#[test]
fn make_bindings_invokes_the_documented_generator() {
    let output = Command::new("make")
        .args(["-n", "bindings"])
        .current_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .expect("make should be installed");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.trim() == "./scripts/generate-bindings.sh"));
    assert!(repo_file("CONTRIBUTING.md").contains("make bindings"));
}

#[test]
fn abi_summary_is_generated_as_readable_rust() {
    let generator = repo_file("scripts/generate-abi.sh");
    assert!(generator.lines().any(|line| {
        line.starts_with("stellar contract info interface ")
            && line.contains("--output rust")
            && line.ends_with(r#"> "$FRESH_SUMMARY""#)
    }));
    let summary = repo_file("contract/interface-summary.txt");
    assert!(summary.contains("pub trait Contract"));
    assert!(summary.contains("fn expire_treasury_proposal("));
}

// ==================== #723: markdown table column counts ====================

/// Every `.md` file in the checkout, skipping VCS metadata and build output.
fn markdown_files() -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("directory must be readable") {
            let path = entry.expect("dir entry").path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if path.is_dir() && !matches!(name, ".git" | "target" | "node_modules") {
                walk(&path, out);
            } else if path.is_file() && name.ends_with(".md") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
        &mut out,
    );
    out
}

/// `|` characters in `line` that are not escaped with a preceding backslash.
fn unescaped_pipes(line: &str) -> usize {
    let mut pipes = 0;
    let mut backslashes = 0;
    for c in line.chars() {
        match c {
            '\\' => backslashes += 1,
            '|' => {
                if backslashes % 2 == 0 {
                    pipes += 1;
                }
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
    }
    pipes
}

/// A markdown table separator row: only `|`, `-`, `:` and whitespace, with at
/// least one `-`.
fn is_table_separator(line: &str) -> bool {
    line.starts_with('|')
        && line.contains('-')
        && line
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

/// Mismatches between a table's header, separator and data rows, as
/// `line N: ...` descriptions. Fenced code blocks are skipped so example
/// tables in documentation are not parsed as real ones.
fn table_pipe_mismatches(markdown: &str) -> Vec<String> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut mismatches = Vec::new();
    let mut in_fence = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            i += 1;
            continue;
        }
        if !in_fence
            && line.starts_with('|')
            && i + 1 < lines.len()
            && is_table_separator(lines[i + 1].trim())
        {
            let header = unescaped_pipes(line);
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim().starts_with('|') {
                let row = lines[j].trim();
                let found = unescaped_pipes(row);
                if found != header {
                    mismatches.push(format!(
                        "line {}: {found} pipes in `{row}`, header has {header}",
                        j + 1
                    ));
                }
                j += 1;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    mismatches
}

#[test]
fn every_markdown_table_row_matches_its_headers_column_count() {
    let mut files = 0;
    let mut mismatches = Vec::new();
    for path in markdown_files() {
        files += 1;
        let text = fs::read_to_string(&path).expect("markdown file must be readable");
        mismatches.extend(
            table_pipe_mismatches(&text)
                .into_iter()
                .map(|m| format!("{}: {m}", path.display())),
        );
    }
    assert!(files > 0, "no markdown files found");
    assert!(
        mismatches.is_empty(),
        "markdown tables with mismatched column counts:\n{}",
        mismatches.join("\n")
    );
}

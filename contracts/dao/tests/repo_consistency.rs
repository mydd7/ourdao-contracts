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

fn markdown_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut dirs = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("directory must be readable") {
            let entry = entry.expect("directory entry");
            let kind = entry.file_type().expect("file type");
            let name = entry.file_name();
            if kind.is_dir() {
                if !matches!(name.to_str(), Some(".git" | "target" | "node_modules")) {
                    dirs.push(entry.path());
                }
            } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "md") {
                files.push(entry.path());
            }
        }
    }
    files
}

fn table_cells(row: &str) -> Vec<&str> {
    let mut escaped = false;
    let mut cells: Vec<_> = row
        .trim()
        .split(|c| {
            let separator = c == '|' && !escaped;
            escaped = c == '\\' && !escaped;
            separator
        })
        .map(str::trim)
        .collect();
    if cells.first() == Some(&"") {
        cells.remove(0);
    }
    if cells.last() == Some(&"") {
        cells.pop();
    }
    cells
}

fn table_mismatches(markdown: &str) -> Vec<String> {
    let mut mismatches = Vec::new();
    let mut fence: Option<&str> = None;
    let mut header = None;
    let mut width = None;
    for (i, line) in markdown.lines().map(str::trim).enumerate() {
        if let Some(marker) = fence {
            if line.starts_with(marker) && line.bytes().all(|b| b == marker.as_bytes()[0]) {
                fence = None;
            }
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            let len = line
                .bytes()
                .take_while(|b| *b == line.as_bytes()[0])
                .count();
            fence = Some(&line[..len]);
        }
        if fence.is_some() || !line.contains('|') {
            header = None;
            width = None;
            continue;
        }

        let cells = table_cells(line);
        if width.is_none()
            && !cells.is_empty()
            && cells.iter().all(|cell| {
                let dashes = cell.trim_matches(':');
                !dashes.is_empty() && dashes.bytes().all(|b| b == b'-')
            })
        {
            width = header;
        }
        if let Some(expected) = width {
            if cells.len() != expected {
                mismatches.push(format!(
                    "line {}: {} columns, header has {expected}: {line}",
                    i + 1,
                    cells.len()
                ));
            }
        }
        header = Some(cells.len());
    }
    mismatches
}

#[test]
fn markdown_table_widths_ignore_escaped_pipes_and_fenced_code() {
    let markdown = "A | B\n| :--- | ---: |\nx\\|y | z\n\n````md\n```\n| A | B |\n| --- |\n````";
    assert!(table_mismatches(markdown).is_empty());
    assert_eq!(table_cells(r"| x\\| y |"), [r"x\\", "y"]);
    let bad = table_mismatches("| A | B |\n| --- | --- | --- |\n| only one |");
    assert_eq!(bad.len(), 2);
    assert!(bad[0].starts_with("line 2:"));
    assert!(bad[1].starts_with("line 3:"));
}

#[test]
fn every_markdown_table_row_matches_its_headers_column_count() {
    let files = markdown_files();
    assert!(!files.is_empty(), "no markdown files found");
    let mut mismatches = Vec::new();
    for path in files {
        let text = fs::read_to_string(&path).expect("markdown file must be readable");
        mismatches.extend(
            table_mismatches(&text)
                .into_iter()
                .map(|m| format!("{}: {m}", path.display())),
        );
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

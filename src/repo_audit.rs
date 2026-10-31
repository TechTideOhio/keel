use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoCheckResult {
    pub name: String,
    pub passed: bool,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoAuditReport {
    pub repo_path: String,
    pub passed_checks: usize,
    pub total_checks: usize,
    pub passed: bool,
    pub checks: Vec<RepoCheckResult>,
}

pub fn audit_repository(repo_dir: &Path) -> Result<RepoAuditReport> {
    let mut checks = Vec::new();

    // 1. Required files
    let required_files = &[
        "Cargo.toml",
        "README.md",
        "LICENSE",
        "SECURITY.md",
        "CONTRIBUTING.md",
        "CHANGELOG.md",
        "AGENTS.md",
    ];
    let mut missing_files = Vec::new();
    for f in required_files {
        if !repo_dir.join(f).exists() {
            missing_files.push(*f);
        }
    }
    if missing_files.is_empty() {
        checks.push(RepoCheckResult {
            name: "required_files".to_string(),
            passed: true,
            severity: "blocker".to_string(),
            message: "all required OSS hygiene files present".to_string(),
        });
    } else {
        checks.push(RepoCheckResult {
            name: "required_files".to_string(),
            passed: false,
            severity: "blocker".to_string(),
            message: format!("missing required files: {missing_files:?}"),
        });
    }

    // 2. Pinned rust-toolchain.toml
    let toolchain_file = repo_dir.join("rust-toolchain.toml");
    if toolchain_file.exists() {
        let content = std::fs::read_to_string(&toolchain_file).unwrap_or_default();
        if content.contains("channel = \"stable\"") {
            checks.push(RepoCheckResult {
                name: "pinned_toolchain".to_string(),
                passed: true,
                severity: "blocker".to_string(),
                message: "rust-toolchain.toml present and pinned to stable".to_string(),
            });
        } else {
            checks.push(RepoCheckResult {
                name: "pinned_toolchain".to_string(),
                passed: false,
                severity: "blocker".to_string(),
                message: "rust-toolchain.toml missing stable channel pin".to_string(),
            });
        }
    } else {
        checks.push(RepoCheckResult {
            name: "pinned_toolchain".to_string(),
            passed: false,
            severity: "blocker".to_string(),
            message: "missing rust-toolchain.toml".to_string(),
        });
    }

    // 3. .gitattributes linguist-vendored
    let gitattributes_file = repo_dir.join(".gitattributes");
    if gitattributes_file.exists() {
        let content = std::fs::read_to_string(&gitattributes_file).unwrap_or_default();
        if content.contains("linguist-vendored") {
            checks.push(RepoCheckResult {
                name: "linguist_vendored".to_string(),
                passed: true,
                severity: "graded".to_string(),
                message: ".gitattributes configures linguist-vendored for 100% Rust reporting"
                    .to_string(),
            });
        } else {
            checks.push(RepoCheckResult {
                name: "linguist_vendored".to_string(),
                passed: false,
                severity: "graded".to_string(),
                message: ".gitattributes missing linguist-vendored annotations".to_string(),
            });
        }
    } else {
        checks.push(RepoCheckResult {
            name: "linguist_vendored".to_string(),
            passed: false,
            severity: "graded".to_string(),
            message: "missing .gitattributes".to_string(),
        });
    }

    // 4. CI workflow with pull_request trigger
    let ci_workflow = repo_dir.join(".github/workflows/ci.yml");
    if ci_workflow.exists() {
        let content = std::fs::read_to_string(&ci_workflow).unwrap_or_default();
        if content.contains("pull_request:") {
            checks.push(RepoCheckResult {
                name: "ci_pull_request_trigger".to_string(),
                passed: true,
                severity: "blocker".to_string(),
                message: "CI workflow includes pull_request trigger".to_string(),
            });
        } else {
            checks.push(RepoCheckResult {
                name: "ci_pull_request_trigger".to_string(),
                passed: false,
                severity: "blocker".to_string(),
                message: "CI workflow missing pull_request trigger".to_string(),
            });
        }
    } else {
        checks.push(RepoCheckResult {
            name: "ci_pull_request_trigger".to_string(),
            passed: false,
            severity: "blocker".to_string(),
            message: "missing .github/workflows/ci.yml".to_string(),
        });
    }

    // 5. Pinned 40-char commit SHAs in GitHub Actions
    let workflows_dir = repo_dir.join(".github/workflows");
    let mut unpinned_actions = Vec::new();
    if workflows_dir.exists() {
        if let Ok(entries) = std::fs::read_dir(&workflows_dir) {
            for entry in entries.flatten() {
                if let Ok(content) = std::fs::read_to_string(entry.path()) {
                    for line in content.lines() {
                        let trimmed = line.trim();
                        if trimmed.starts_with("uses:") {
                            let action = trimmed.trim_start_matches("uses:").trim();
                            if !action.starts_with("./") && action.contains('@') {
                                let parts: Vec<&str> = action.split('@').collect();
                                if parts.len() == 2 {
                                    let sha = parts[1];
                                    let is_40_hex = sha.len() == 40
                                        && sha.chars().all(|c| c.is_ascii_hexdigit());
                                    if !is_40_hex {
                                        unpinned_actions.push(format!(
                                            "{}: {}",
                                            entry.file_name().to_string_lossy(),
                                            action
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if unpinned_actions.is_empty() {
        checks.push(RepoCheckResult {
            name: "pinned_action_shas".to_string(),
            passed: true,
            severity: "blocker".to_string(),
            message: "all GitHub Actions pinned to immutable 40-char commit SHAs".to_string(),
        });
    } else {
        checks.push(RepoCheckResult {
            name: "pinned_action_shas".to_string(),
            passed: false,
            severity: "blocker".to_string(),
            message: format!("unpinned actions found: {unpinned_actions:?}"),
        });
    }

    // 6. Typography gate (zero em-dash and zero en-dash)
    let mut bad_typography_files = Vec::new();
    check_typography_recursive(repo_dir, repo_dir, &mut bad_typography_files);
    if bad_typography_files.is_empty() {
        checks.push(RepoCheckResult {
            name: "typography_zero_em_dash".to_string(),
            passed: true,
            severity: "blocker".to_string(),
            message: "zero em-dashes and zero en-dashes across repository files".to_string(),
        });
    } else {
        checks.push(RepoCheckResult {
            name: "typography_zero_em_dash".to_string(),
            passed: false,
            severity: "blocker".to_string(),
            message: format!(
                "forbidden em-dash or en-dash in files: {:?}",
                &bad_typography_files[..bad_typography_files.len().min(5)]
            ),
        });
    }

    // 7. Secret hygiene
    let forbidden_secret_files = &[".env", ".env.local", "id_rsa", "id_ed25519"];
    let mut leaked_files = Vec::new();
    for f in forbidden_secret_files {
        if repo_dir.join(f).exists() {
            leaked_files.push(*f);
        }
    }
    if leaked_files.is_empty() {
        checks.push(RepoCheckResult {
            name: "secret_hygiene".to_string(),
            passed: true,
            severity: "blocker".to_string(),
            message: "no secret files present in repository root".to_string(),
        });
    } else {
        checks.push(RepoCheckResult {
            name: "secret_hygiene".to_string(),
            passed: false,
            severity: "blocker".to_string(),
            message: format!("secret files detected: {leaked_files:?}"),
        });
    }

    // 8. Cargo release profile (lto and strip)
    let cargo_file = repo_dir.join("Cargo.toml");
    if cargo_file.exists() {
        let content = std::fs::read_to_string(&cargo_file).unwrap_or_default();
        let has_lto = content.contains("lto = true");
        let has_strip = content.contains("strip = true");
        if has_lto && has_strip {
            checks.push(RepoCheckResult {
                name: "cargo_release_profile".to_string(),
                passed: true,
                severity: "graded".to_string(),
                message: "release profile configures lto=true and strip=true".to_string(),
            });
        } else {
            checks.push(RepoCheckResult {
                name: "cargo_release_profile".to_string(),
                passed: false,
                severity: "graded".to_string(),
                message: "release profile missing lto=true or strip=true".to_string(),
            });
        }
    } else {
        checks.push(RepoCheckResult {
            name: "cargo_release_profile".to_string(),
            passed: false,
            severity: "graded".to_string(),
            message: "missing Cargo.toml".to_string(),
        });
    }

    let passed_checks = checks.iter().filter(|c| c.passed).count();
    let total_checks = checks.len();
    let passed = passed_checks == total_checks;

    Ok(RepoAuditReport {
        repo_path: repo_dir.to_string_lossy().to_string(),
        passed_checks,
        total_checks,
        passed,
        checks,
    })
}

fn check_typography_recursive(current: &Path, root: &Path, bad_files: &mut Vec<String>) {
    if let Ok(entries) = std::fs::read_dir(current) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "target" || name == ".git" {
                continue;
            }
            if p.is_dir() {
                check_typography_recursive(&p, root, bad_files);
            } else if p.is_file() {
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if matches!(ext, "rs" | "md" | "toml" | "json" | "jsonl") {
                    if let Ok(content) = std::fs::read_to_string(&p) {
                        if content.contains('\u{2014}') || content.contains('\u{2013}') {
                            if let Ok(rel) = p.strip_prefix(root) {
                                bad_files.push(rel.to_string_lossy().to_string());
                            } else {
                                bad_files.push(p.to_string_lossy().to_string());
                            }
                        }
                    }
                }
            }
        }
    }
}

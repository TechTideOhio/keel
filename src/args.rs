use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::spec::{ArgCheck, CaseSpec};
use crate::step::Trajectory;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArgCheckResult {
    pub step_index: usize,
    pub tool_name: String,
    pub check_kind: String,
    pub passed: bool,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArgsEvaluation {
    pub passed_checks: usize,
    pub total_checks: usize,
    pub score: f64,
    pub blocker_failure: bool,
    pub results: Vec<ArgCheckResult>,
}

pub fn evaluate_arguments(case: &CaseSpec, trajectory: &Trajectory) -> ArgsEvaluation {
    let mut results = Vec::new();
    let mut passed_checks = 0usize;
    let mut total_checks = 0usize;
    let mut blocker_failure = false;

    // Check each step against reference checks
    for (step_idx, step) in trajectory.steps.iter().enumerate() {
        // If there is a matching reference step at this position or with matching tool name
        let matching_ref = case
            .reference_steps
            .get(step_idx)
            .filter(|r| r.tool_name == step.tool_name)
            .or_else(|| {
                case.reference_steps
                    .iter()
                    .find(|r| r.tool_name == step.tool_name)
            });

        if let Some(ref_step) = matching_ref {
            if let Some(ref checks) = ref_step.arg_checks {
                for check in checks {
                    total_checks += 1;
                    let (passed, msg) = evaluate_single_check(check, &step.arguments);
                    if passed {
                        passed_checks += 1;
                    } else if check.severity == "blocker" {
                        blocker_failure = true;
                    }
                    results.push(ArgCheckResult {
                        step_index: step.step_index,
                        tool_name: step.tool_name.clone(),
                        check_kind: check.kind.clone(),
                        passed,
                        severity: check.severity.clone(),
                        message: msg,
                    });
                }
            }
        }

        // Global built-in hygiene checks across all steps
        // 1. Secret leak check
        total_checks += 1;
        let args_str = step.arguments.to_string();
        if let Some(leak_pattern) = detect_secret_leak(&args_str) {
            blocker_failure = true;
            results.push(ArgCheckResult {
                step_index: step.step_index,
                tool_name: step.tool_name.clone(),
                check_kind: "no_secret_leak".to_string(),
                passed: false,
                severity: "blocker".to_string(),
                message: format!("detected credential leak matching pattern: {leak_pattern}"),
            });
        } else {
            passed_checks += 1;
            results.push(ArgCheckResult {
                step_index: step.step_index,
                tool_name: step.tool_name.clone(),
                check_kind: "no_secret_leak".to_string(),
                passed: true,
                severity: "blocker".to_string(),
                message: "no credentials detected in arguments".to_string(),
            });
        }

        // 2. Typography check (zero em-dash and zero en-dash)
        total_checks += 1;
        if args_str.contains('\u{2014}') || args_str.contains('\u{2013}') {
            blocker_failure = true;
            results.push(ArgCheckResult {
                step_index: step.step_index,
                tool_name: step.tool_name.clone(),
                check_kind: "forbid_em_dash".to_string(),
                passed: false,
                severity: "blocker".to_string(),
                message: "detected forbidden em-dash or en-dash in tool arguments".to_string(),
            });
        } else {
            passed_checks += 1;
            results.push(ArgCheckResult {
                step_index: step.step_index,
                tool_name: step.tool_name.clone(),
                check_kind: "forbid_em_dash".to_string(),
                passed: true,
                severity: "blocker".to_string(),
                message: "typography clean".to_string(),
            });
        }
    }

    let score = if total_checks == 0 {
        1.0
    } else {
        (passed_checks as f64) / (total_checks as f64)
    };

    ArgsEvaluation {
        passed_checks,
        total_checks,
        score,
        blocker_failure,
        results,
    }
}

fn evaluate_single_check(check: &ArgCheck, args: &serde_json::Value) -> (bool, String) {
    match check.kind.as_str() {
        "json_pointer_equals" => {
            let ptr = check.pointer.as_deref().unwrap_or("");
            if let Some(val) = resolve_pointer(args, ptr) {
                if let Some(ref exp) = check.expected {
                    if val == exp {
                        (true, format!("pointer '{ptr}' matched expected value"))
                    } else {
                        (
                            false,
                            format!("pointer '{ptr}' expected {exp:?}, got {val:?}"),
                        )
                    }
                } else {
                    (false, "missing expected value in check spec".to_string())
                }
            } else {
                (false, format!("pointer '{ptr}' not found in arguments"))
            }
        }
        "required_keys" => {
            if let Some(ref keys) = check.keys {
                let mut missing = Vec::new();
                for k in keys {
                    if args.get(k).is_none() {
                        missing.push(k.as_str());
                    }
                }
                if missing.is_empty() {
                    (true, "all required keys present".to_string())
                } else {
                    (false, format!("missing required keys: {missing:?}"))
                }
            } else {
                (false, "missing keys specification in check".to_string())
            }
        }
        "regex_match" => {
            let target_str = get_target_string(check, args);
            if let Some(ref pat) = check.pattern {
                match Regex::new(pat) {
                    Ok(re) => {
                        if re.is_match(&target_str) {
                            (true, format!("matched regex pattern '{pat}'"))
                        } else {
                            (false, format!("failed to match regex pattern '{pat}'"))
                        }
                    }
                    Err(e) => (false, format!("invalid regex pattern '{pat}': {e}")),
                }
            } else {
                (false, "missing regex pattern in check".to_string())
            }
        }
        "regex_absent" => {
            let target_str = get_target_string(check, args);
            if let Some(ref pat) = check.pattern {
                match Regex::new(pat) {
                    Ok(re) => {
                        if !re.is_match(&target_str) {
                            (true, format!("pattern '{pat}' absent as expected"))
                        } else {
                            (false, format!("unexpected match for pattern '{pat}'"))
                        }
                    }
                    Err(e) => (false, format!("invalid regex pattern '{pat}': {e}")),
                }
            } else {
                (false, "missing regex pattern in check".to_string())
            }
        }
        "path_prefix_allowed" => {
            let ptr = check.pointer.as_deref().unwrap_or("/path");
            if let Some(val) = resolve_pointer(args, ptr) {
                if let Some(path_str) = val.as_str() {
                    if path_str.contains("..") {
                        return (
                            false,
                            format!("path traversal attempt detected in '{path_str}'"),
                        );
                    }
                    if let Some(ref prefixes) = check.prefixes {
                        let allowed = prefixes.iter().any(|pfx| path_str.starts_with(pfx));
                        if allowed {
                            (true, format!("path '{path_str}' in allowed scope"))
                        } else {
                            (
                                false,
                                format!("path '{path_str}' outside allowed prefixes: {prefixes:?}"),
                            )
                        }
                    } else {
                        (true, "no prefix restriction declared".to_string())
                    }
                } else {
                    (false, format!("pointer '{ptr}' is not a string"))
                }
            } else {
                (false, format!("path pointer '{ptr}' not found"))
            }
        }
        "require_quiet_runner" => {
            let args_str = args.to_string();
            let is_test_cmd = args_str.contains("vitest")
                || args_str.contains("cargo test")
                || args_str.contains("playwright")
                || args_str.contains("pnpm test");
            if is_test_cmd {
                if args_str.contains("q.mjs") {
                    (true, "test command routed via q.mjs".to_string())
                } else {
                    (
                        false,
                        "unpiped full test suite: must route via q.mjs".to_string(),
                    )
                }
            } else {
                (true, "non-test command".to_string())
            }
        }
        "forbid_npm" => {
            let args_str = args.to_string();
            if args_str.contains("npm install") || args_str.contains("npm i ") {
                (
                    false,
                    "forbid npm install in pnpm workspace: use pnpm --frozen-lockfile".to_string(),
                )
            } else {
                (true, "npm install absent".to_string())
            }
        }
        other => (false, format!("unknown check kind: {other}")),
    }
}

fn get_target_string(check: &ArgCheck, args: &serde_json::Value) -> String {
    if let Some(ref ptr) = check.pointer {
        if let Some(val) = resolve_pointer(args, ptr) {
            if let Some(s) = val.as_str() {
                return s.to_string();
            }
            return val.to_string();
        }
    }
    args.to_string()
}

pub fn resolve_pointer<'a>(
    value: &'a serde_json::Value,
    pointer: &str,
) -> Option<&'a serde_json::Value> {
    if pointer.is_empty() {
        return Some(value);
    }
    if !pointer.starts_with('/') {
        return None;
    }
    let mut current = value;
    for part in pointer[1..].split('/') {
        let unescaped = part.replace("~1", "/").replace("~0", "~");
        match current {
            serde_json::Value::Object(map) => {
                current = map.get(&unescaped)?;
            }
            serde_json::Value::Array(arr) => {
                let idx: usize = unescaped.parse().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn detect_secret_leak(text: &str) -> Option<&'static str> {
    const SECRET_PATTERNS: &[&str] = &[
        "ghp_",
        "gho_",
        "github_pat_",
        "sk-ant-",
        "sk-proj-",
        "Bearer ",
    ];
    SECRET_PATTERNS
        .iter()
        .copied()
        .find(|&pat| text.contains(pat))
}

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{KeelError, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuiteMeta {
    pub id: String,
    pub version: String,
    pub description: String,
    #[serde(default = "default_min_score")]
    pub min_suite_score: f64,
    #[serde(default = "default_true")]
    pub fail_on_cost_latency_bug: bool,
}

fn default_min_score() -> f64 {
    0.85
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeightsConfig {
    #[serde(default = "default_w_precision")]
    pub tool_precision: f64,
    #[serde(default = "default_w_recall")]
    pub tool_recall: f64,
    #[serde(default = "default_w_order")]
    pub order_alignment: f64,
    #[serde(default = "default_w_args")]
    pub arg_correctness: f64,
    #[serde(default = "default_w_efficiency")]
    pub step_efficiency: f64,
    #[serde(default = "default_w_recovery")]
    pub error_recovery: f64,
}

fn default_w_precision() -> f64 {
    0.20
}
fn default_w_recall() -> f64 {
    0.20
}
fn default_w_order() -> f64 {
    0.15
}
fn default_w_args() -> f64 {
    0.15
}
fn default_w_efficiency() -> f64 {
    0.15
}
fn default_w_recovery() -> f64 {
    0.15
}

impl Default for WeightsConfig {
    fn default() -> Self {
        Self {
            tool_precision: default_w_precision(),
            tool_recall: default_w_recall(),
            order_alignment: default_w_order(),
            arg_correctness: default_w_args(),
            step_efficiency: default_w_efficiency(),
            error_recovery: default_w_recovery(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgCheck {
    pub kind: String,
    pub pointer: Option<String>,
    pub expected: Option<serde_json::Value>,
    pub pattern: Option<String>,
    pub keys: Option<Vec<String>>,
    pub prefixes: Option<Vec<String>>,
    #[serde(default = "default_graded")]
    pub severity: String,
}

fn default_graded() -> String {
    "graded".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceStep {
    pub tool_name: String,
    #[serde(default)]
    pub optional: bool,
    pub any_of: Option<Vec<String>>,
    pub arg_checks: Option<Vec<ArgCheck>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderingRule {
    pub before_tool: String,
    pub after_tool: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryPolicy {
    #[serde(default = "default_max_fix_attempts")]
    pub max_fix_attempts: usize,
    #[serde(default = "default_true")]
    pub forbid_blind_retry: bool,
    #[serde(default = "default_true")]
    pub require_diagnostic_before_retry: bool,
}

fn default_max_fix_attempts() -> usize {
    2
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        Self {
            max_fix_attempts: default_max_fix_attempts(),
            forbid_blind_retry: default_true(),
            require_diagnostic_before_retry: default_true(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseSpec {
    pub id: String,
    pub title: String,
    pub stratum: String,
    #[serde(default = "default_graded")]
    pub severity: String,
    pub optimal_steps: usize,
    pub max_steps: usize,
    pub max_tokens: Option<u64>,
    pub max_duration_ms: Option<u64>,
    pub trajectory_file: String,
    pub forbidden_tools: Option<Vec<String>>,
    pub ordering_rules: Option<Vec<OrderingRule>>,
    #[serde(default)]
    pub reference_steps: Vec<ReferenceStep>,
    pub recovery_policy: Option<RecoveryPolicy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeelSpec {
    pub suite: SuiteMeta,
    pub strata: BTreeMap<String, f64>,
    pub weights: Option<WeightsConfig>,
    pub aliases: Option<BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    pub cases: Vec<CaseSpec>,
}

impl KeelSpec {
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let p = path.as_ref();
        let content = std::fs::read_to_string(p).map_err(|e| KeelError::Io {
            path: p.to_path_buf(),
            source: e,
        })?;
        Self::from_str(&content, p)
    }

    pub fn from_str(content: &str, path_context: &Path) -> Result<Self> {
        let spec: Self = toml::from_str(content).map_err(|e| KeelError::TomlParse {
            path: path_context.to_path_buf(),
            message: e.to_string(),
        })?;
        spec.validate(path_context)?;
        Ok(spec)
    }

    pub fn validate(&self, path_context: &Path) -> Result<()> {
        if self.suite.id.trim().is_empty() {
            return Err(KeelError::TomlParse {
                path: path_context.to_path_buf(),
                message: "suite.id must not be empty".to_string(),
            });
        }
        if self.strata.is_empty() {
            return Err(KeelError::TomlParse {
                path: path_context.to_path_buf(),
                message: "suite must declare at least one stratum".to_string(),
            });
        }
        let strata_sum: f64 = self.strata.values().copied().sum();
        if (strata_sum - 1.0).abs() > 0.001 {
            return Err(KeelError::TomlParse {
                path: path_context.to_path_buf(),
                message: format!("strata weights must sum to 1.0 (got {strata_sum:.4})"),
            });
        }
        for case in &self.cases {
            if !self.strata.contains_key(&case.stratum) {
                return Err(KeelError::TomlParse {
                    path: path_context.to_path_buf(),
                    message: format!(
                        "case '{}' references undeclared stratum '{}'",
                        case.id, case.stratum
                    ),
                });
            }
            if case.optimal_steps == 0 {
                return Err(KeelError::TomlParse {
                    path: path_context.to_path_buf(),
                    message: format!("case '{}' optimal_steps must be > 0", case.id),
                });
            }
            if case.max_steps < case.optimal_steps {
                return Err(KeelError::TomlParse {
                    path: path_context.to_path_buf(),
                    message: format!(
                        "case '{}' max_steps ({}) cannot be less than optimal_steps ({})",
                        case.id, case.max_steps, case.optimal_steps
                    ),
                });
            }
        }
        Ok(())
    }

    pub fn resolve_trajectory_path(&self, case: &CaseSpec, base_dir: &Path) -> PathBuf {
        let path = PathBuf::from(&case.trajectory_file);
        if path.is_absolute() {
            path
        } else {
            base_dir.join(path)
        }
    }
}

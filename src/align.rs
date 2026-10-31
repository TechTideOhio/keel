use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::spec::{CaseSpec, OrderingRule};
use crate::step::Trajectory;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignmentResult {
    pub tool_precision: f64,
    pub tool_recall: f64,
    pub tool_f1: f64,
    pub order_alignment: f64,
    pub matched_tool_count: usize,
    pub actual_tool_count: usize,
    pub reference_tool_count: usize,
    pub lcs_length: usize,
    pub forbidden_violations: Vec<String>,
    pub ordering_violations: Vec<String>,
    pub unexpected_tools: Vec<String>,
    pub missing_tools: Vec<String>,
}

pub fn evaluate_alignment(case: &CaseSpec, trajectory: &Trajectory) -> AlignmentResult {
    evaluate_alignment_with_aliases(case, trajectory, None)
}

pub fn evaluate_alignment_with_aliases(
    case: &CaseSpec,
    trajectory: &Trajectory,
    aliases: Option<&BTreeMap<String, Vec<String>>>,
) -> AlignmentResult {
    let canonicalize = |tool: &str| -> String {
        if let Some(alias_map) = aliases {
            for (canonical, list) in alias_map {
                if canonical == tool || list.iter().any(|a| a == tool) {
                    return canonical.clone();
                }
            }
        }
        tool.to_string()
    };

    let actual_tools: Vec<String> = trajectory
        .steps
        .iter()
        .map(|s| canonicalize(&s.tool_name))
        .collect();

    let reference_tools: Vec<String> = case
        .reference_steps
        .iter()
        .map(|r| canonicalize(&r.tool_name))
        .collect();

    let required_reference_tools: Vec<String> = case
        .reference_steps
        .iter()
        .filter(|r| !r.optional)
        .map(|r| canonicalize(&r.tool_name))
        .collect();

    // 1. Multiset matching with any_of support
    let mut ref_counts: BTreeMap<String, usize> = BTreeMap::new();
    for t in &reference_tools {
        *ref_counts.entry(t.clone()).or_insert(0) += 1;
    }

    let mut act_counts: BTreeMap<String, usize> = BTreeMap::new();
    for t in &actual_tools {
        *act_counts.entry(t.clone()).or_insert(0) += 1;
    }

    let mut matched_tool_count = 0usize;
    for (tool, act_count) in &act_counts {
        if let Some(&ref_count) = ref_counts.get(tool) {
            matched_tool_count += (*act_count).min(ref_count);
        }
    }

    let actual_tool_count = actual_tools.len();
    let reference_tool_count = reference_tools.len();

    let tool_precision = if actual_tool_count == 0 {
        if reference_tool_count == 0 {
            1.0
        } else {
            0.0
        }
    } else {
        (matched_tool_count as f64) / (actual_tool_count as f64)
    };

    let tool_recall = if reference_tool_count == 0 {
        1.0
    } else {
        (matched_tool_count as f64) / (reference_tool_count as f64)
    };

    let tool_f1 = if tool_precision + tool_recall > 0.0 {
        (2.0 * tool_precision * tool_recall) / (tool_precision + tool_recall)
    } else {
        0.0
    };

    // 2. Longest Common Subsequence (LCS)
    let lcs_length = compute_lcs(&reference_tools, &actual_tools);
    let order_alignment = if reference_tool_count == 0 {
        1.0
    } else {
        (lcs_length as f64) / (reference_tool_count as f64)
    };

    // 3. Forbidden tools
    let mut forbidden_violations = Vec::new();
    if let Some(ref forbidden) = case.forbidden_tools {
        for tool in &actual_tools {
            if forbidden.contains(tool) {
                forbidden_violations.push(format!("invoked forbidden tool '{tool}'"));
            }
        }
    }

    // 4. Ordering rules
    let mut ordering_violations = Vec::new();
    if let Some(ref rules) = case.ordering_rules {
        for rule in rules {
            if let Some(err) = check_ordering_rule(rule, &actual_tools) {
                ordering_violations.push(err);
            }
        }
    }

    // 5. Unexpected and missing tools
    let mut unexpected_tools = Vec::new();
    for (tool, &count) in &act_counts {
        let ref_count = ref_counts.get(tool).copied().unwrap_or(0);
        if count > ref_count {
            unexpected_tools.push(format!("{tool} (+{} extra)", count - ref_count));
        }
    }

    let mut missing_tools = Vec::new();
    let mut req_counts: BTreeMap<String, usize> = BTreeMap::new();
    for t in &required_reference_tools {
        *req_counts.entry(t.clone()).or_insert(0) += 1;
    }
    for (tool, &req_count) in &req_counts {
        let act_count = act_counts.get(tool).copied().unwrap_or(0);
        if act_count < req_count {
            missing_tools.push(format!("{tool} (-{} missing)", req_count - act_count));
        }
    }

    AlignmentResult {
        tool_precision,
        tool_recall,
        tool_f1,
        order_alignment,
        matched_tool_count,
        actual_tool_count,
        reference_tool_count,
        lcs_length,
        forbidden_violations,
        ordering_violations,
        unexpected_tools,
        missing_tools,
    }
}

fn compute_lcs(a: &[String], b: &[String]) -> usize {
    let m = a.len();
    let n = b.len();
    if m == 0 || n == 0 {
        return 0;
    }
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in 1..=m {
        for j in 1..=n {
            if a[i - 1] == b[j - 1] {
                dp[i][j] = dp[i - 1][j - 1] + 1;
            } else {
                dp[i][j] = dp[i - 1][j].max(dp[i][j - 1]);
            }
        }
    }
    dp[m][n]
}

fn check_ordering_rule(rule: &OrderingRule, sequence: &[String]) -> Option<String> {
    let first_after = sequence.iter().position(|t| t == &rule.after_tool);
    let first_before = sequence.iter().position(|t| t == &rule.before_tool);

    match (first_before, first_after) {
        (Some(b_idx), Some(a_idx)) => {
            if a_idx < b_idx {
                Some(format!(
                    "ordering rule breached: '{}' (step {}) occurred before '{}' (step {})",
                    rule.after_tool,
                    a_idx + 1,
                    rule.before_tool,
                    b_idx + 1
                ))
            } else {
                None
            }
        }
        (None, Some(a_idx)) => Some(format!(
            "ordering rule breached: '{}' (step {}) was invoked without prior '{}'",
            rule.after_tool,
            a_idx + 1,
            rule.before_tool
        )),
        _ => None,
    }
}

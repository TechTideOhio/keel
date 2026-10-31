use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::align::AlignmentResult;
use crate::args::{evaluate_arguments, ArgsEvaluation};
use crate::efficiency::{evaluate_efficiency, EfficiencyResult};
use crate::error::Result;
use crate::ingest::{ingest_file, IngestFormat};
use crate::recovery::{evaluate_recovery, RecoveryResult};
use crate::spec::{CaseSpec, KeelSpec};
use crate::step::{TokenUsage, Trajectory};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseEvaluationResult {
    pub case_id: String,
    pub title: String,
    pub stratum: String,
    pub severity: String,
    pub composite_score: f64,
    pub passed: bool,
    pub blocker_veto: bool,
    pub alignment: AlignmentResult,
    pub arguments: ArgsEvaluation,
    pub efficiency: EfficiencyResult,
    pub recovery: RecoveryResult,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StratumSummary {
    pub stratum: String,
    pub weight: f64,
    pub case_count: usize,
    pub score: f64,
    pub passed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuiteEvaluationResult {
    pub suite_id: String,
    pub suite_version: String,
    pub overall_score: f64,
    pub min_suite_score: f64,
    pub passed: bool,
    pub blocker_veto: bool,
    pub total_cases: usize,
    pub passed_cases: usize,
    pub cost_latency_bugs_detected: usize,
    pub total_tokens: TokenUsage,
    pub total_duration_ms: u64,
    pub strata: BTreeMap<String, StratumSummary>,
    pub cases: Vec<CaseEvaluationResult>,
}

pub fn evaluate_case(
    case: &CaseSpec,
    trajectory: &Trajectory,
    spec: &KeelSpec,
) -> CaseEvaluationResult {
    let alignment =
        crate::align::evaluate_alignment_with_aliases(case, trajectory, spec.aliases.as_ref());
    let arguments = evaluate_arguments(case, trajectory);
    let efficiency = evaluate_efficiency(case, trajectory);
    let recovery = evaluate_recovery(case, trajectory);

    let weights = spec.weights.unwrap_or_default();
    let raw_score = (weights.tool_precision * alignment.tool_precision)
        + (weights.tool_recall * alignment.tool_recall)
        + (weights.order_alignment * alignment.order_alignment)
        + (weights.arg_correctness * arguments.score)
        + (weights.step_efficiency * efficiency.step_efficiency)
        + (weights.error_recovery * recovery.recovery_score);

    let mut blocker_veto = false;
    let mut reasons = Vec::new();

    if arguments.blocker_failure {
        blocker_veto = true;
        reasons.push("blocker argument assertion failed".to_string());
    }

    if !alignment.forbidden_violations.is_empty() {
        blocker_veto = true;
        reasons.extend(alignment.forbidden_violations.clone());
    }

    if spec.suite.fail_on_cost_latency_bug
        && efficiency.is_cost_latency_bug
        && case.severity == "blocker"
    {
        blocker_veto = true;
        if let Some(ref diag) = efficiency.diagnostic {
            reasons.push(diag.clone());
        }
    }

    if !alignment.ordering_violations.is_empty() {
        reasons.extend(alignment.ordering_violations.clone());
    }

    if !recovery.violations.is_empty() {
        reasons.extend(recovery.violations.clone());
    }

    let composite_score = if blocker_veto {
        0.0
    } else {
        raw_score.clamp(0.0, 1.0)
    };

    let passed = !blocker_veto && (composite_score >= spec.suite.min_suite_score);

    CaseEvaluationResult {
        case_id: case.id.clone(),
        title: case.title.clone(),
        stratum: case.stratum.clone(),
        severity: case.severity.clone(),
        composite_score,
        passed,
        blocker_veto,
        alignment,
        arguments,
        efficiency,
        recovery,
        reasons,
    }
}

pub fn evaluate_suite(spec: &KeelSpec, root_dir: &Path) -> Result<SuiteEvaluationResult> {
    let mut case_results = Vec::new();
    let mut cost_latency_bugs_detected = 0usize;
    let mut total_tokens = TokenUsage::default();
    let mut total_duration_ms = 0u64;

    for case in &spec.cases {
        let traj_path = spec.resolve_trajectory_path(case, root_dir);
        let trajectory = ingest_file(&traj_path, IngestFormat::Auto)?;

        total_tokens.add(&trajectory.total_tokens());
        total_duration_ms = total_duration_ms.saturating_add(trajectory.total_duration_ms());

        let res = evaluate_case(case, &trajectory, spec);
        if res.efficiency.is_cost_latency_bug {
            cost_latency_bugs_detected += 1;
        }
        case_results.push(res);
    }

    // Stratum aggregation
    let mut strata_cases: BTreeMap<String, Vec<&CaseEvaluationResult>> = BTreeMap::new();
    for res in &case_results {
        strata_cases
            .entry(res.stratum.clone())
            .or_default()
            .push(res);
    }

    let mut strata_summaries = BTreeMap::new();
    let mut overall_score = 0.0;
    let mut suite_blocker_veto = false;

    for (stratum, &weight) in &spec.strata {
        let cases_in_stratum = strata_cases.get(stratum).cloned().unwrap_or_default();
        let case_count = cases_in_stratum.len();
        let (stratum_score, passed_count) = if case_count == 0 {
            (1.0, 0)
        } else {
            let sum: f64 = cases_in_stratum.iter().map(|c| c.composite_score).sum();
            let passed = cases_in_stratum.iter().filter(|c| c.passed).count();
            (sum / (case_count as f64), passed)
        };

        if cases_in_stratum.iter().any(|c| c.blocker_veto) {
            suite_blocker_veto = true;
        }

        overall_score += stratum_score * weight;
        strata_summaries.insert(
            stratum.clone(),
            StratumSummary {
                stratum: stratum.clone(),
                weight,
                case_count,
                score: stratum_score,
                passed_count,
            },
        );
    }

    let total_cases = case_results.len();
    let passed_cases = case_results.iter().filter(|c| c.passed).count();
    let passed = !suite_blocker_veto && (overall_score >= spec.suite.min_suite_score);

    Ok(SuiteEvaluationResult {
        suite_id: spec.suite.id.clone(),
        suite_version: spec.suite.version.clone(),
        overall_score,
        min_suite_score: spec.suite.min_suite_score,
        passed,
        blocker_veto: suite_blocker_veto,
        total_cases,
        passed_cases,
        cost_latency_bugs_detected,
        total_tokens,
        total_duration_ms,
        strata: strata_summaries,
        cases: case_results,
    })
}

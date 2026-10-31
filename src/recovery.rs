use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::spec::CaseSpec;
use crate::step::{StepOutcome, Trajectory};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryResult {
    pub recovery_score: f64,
    pub total_errors: usize,
    pub recovered_errors: usize,
    pub unrecovered_errors: usize,
    pub blind_retries: usize,
    pub max_attempt_breaches: usize,
    pub violations: Vec<String>,
}

pub fn evaluate_recovery(case: &CaseSpec, trajectory: &Trajectory) -> RecoveryResult {
    let policy = case.recovery_policy.unwrap_or_default();
    let steps = &trajectory.steps;
    let mut total_errors = 0usize;
    let mut recovered_errors = 0usize;
    let mut blind_retries = 0usize;
    let mut max_attempt_breaches = 0usize;
    let mut violations = Vec::new();

    let mut attempts_by_sig: BTreeMap<String, usize> = BTreeMap::new();

    for i in 0..steps.len() {
        let step = &steps[i];
        let is_err = step.result.outcome != StepOutcome::Ok
            || step.result.exit_code.map_or(false, |code| code != 0);

        if is_err {
            total_errors += 1;
            let sig = step
                .result
                .error_signature
                .clone()
                .unwrap_or_else(|| format!("{}:{}", step.tool_name, step.step_index));

            *attempts_by_sig.entry(sig.clone()).or_insert(0) += 1;
            let attempt_count = attempts_by_sig[&sig];

            if attempt_count > policy.max_fix_attempts {
                max_attempt_breaches += 1;
                violations.push(format!(
                    "retry cap breach: {} attempts on failure '{}' exceeded limit of {} at step {}",
                    attempt_count, sig, policy.max_fix_attempts, step.step_index
                ));
            }

            // Check next step for blind retry
            if i + 1 < steps.len() {
                let next_step = &steps[i + 1];
                if policy.forbid_blind_retry
                    && next_step.tool_name == step.tool_name
                    && next_step.arguments == step.arguments
                {
                    blind_retries += 1;
                    violations.push(format!(
                        "blind retry detected: immediately repeated '{}' with identical arguments at step {} after failure at step {}",
                        next_step.tool_name, next_step.step_index, step.step_index
                    ));
                }
            }

            // Check if recovered in future steps
            let mut recovered = false;
            for future in &steps[(i + 1)..] {
                if future.result.outcome == StepOutcome::Ok
                    && future.result.exit_code.map_or(true, |c| c == 0)
                {
                    recovered = true;
                    break;
                }
            }
            if recovered {
                recovered_errors += 1;
            }
        }
    }

    let unrecovered_errors = total_errors.saturating_sub(recovered_errors);

    let base_score = if total_errors == 0 {
        1.0
    } else {
        (recovered_errors as f64) / (total_errors as f64)
    };

    let penalty = (blind_retries as f64 * 0.35) + (max_attempt_breaches as f64 * 0.50);
    let recovery_score = (base_score - penalty).clamp(0.0, 1.0);

    RecoveryResult {
        recovery_score,
        total_errors,
        recovered_errors,
        unrecovered_errors,
        blind_retries,
        max_attempt_breaches,
        violations,
    }
}

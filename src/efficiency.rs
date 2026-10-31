use serde::{Deserialize, Serialize};

use crate::spec::CaseSpec;
use crate::step::{TokenUsage, Trajectory};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EfficiencyResult {
    pub step_efficiency: f64,
    pub optimal_steps: usize,
    pub actual_steps: usize,
    pub max_steps: usize,
    pub is_cost_latency_bug: bool,
    pub excess_steps: usize,
    pub wasted_tokens: TokenUsage,
    pub wasted_duration_ms: u64,
    pub identical_call_streaks: Vec<String>,
    pub diagnostic: Option<String>,
}

pub fn evaluate_efficiency(case: &CaseSpec, trajectory: &Trajectory) -> EfficiencyResult {
    let actual_steps = trajectory.steps.len();
    let optimal_steps = case.optimal_steps;
    let max_steps = case.max_steps;

    let step_efficiency = if actual_steps == 0 {
        0.0
    } else if actual_steps <= optimal_steps {
        1.0
    } else {
        (optimal_steps as f64) / (actual_steps as f64)
    };

    let excess_steps = actual_steps.saturating_sub(optimal_steps);

    // Compute wasted tokens and duration from excess steps (steps beyond optimal_steps)
    let mut wasted_tokens = TokenUsage::default();
    let mut wasted_duration_ms = 0u64;

    if actual_steps > optimal_steps {
        for step in &trajectory.steps[optimal_steps..] {
            wasted_tokens.add(&step.tokens);
            wasted_duration_ms = wasted_duration_ms.saturating_add(step.duration_ms);
        }
    }

    // Cost and latency bug condition:
    // 1. actual >= optimal * 3 (e.g. 14 calls when 3 would do)
    // 2. optimal <= 3 and actual >= 10
    // 3. actual > max_steps
    let is_cost_latency_bug = (actual_steps >= optimal_steps.saturating_mul(3) && actual_steps > 3)
        || (optimal_steps <= 3 && actual_steps >= 10)
        || (actual_steps > max_steps);

    // Detect identical consecutive tool call streaks (duplicate tool + arguments)
    let mut identical_call_streaks = Vec::new();
    let mut current_streak = 1usize;

    for i in 1..trajectory.steps.len() {
        let prev = &trajectory.steps[i - 1];
        let curr = &trajectory.steps[i];
        if prev.tool_name == curr.tool_name && prev.arguments == curr.arguments {
            current_streak += 1;
            if current_streak == 2 {
                identical_call_streaks.push(format!(
                    "consecutive identical calls to '{}' at steps {} and {}",
                    curr.tool_name, prev.step_index, curr.step_index
                ));
            } else if current_streak > 2 {
                identical_call_streaks.push(format!(
                    "streak of {} identical calls to '{}' up to step {}",
                    current_streak, curr.tool_name, curr.step_index
                ));
            }
        } else {
            current_streak = 1;
        }
    }

    let diagnostic = if is_cost_latency_bug {
        Some(format!(
            "CostLatencyBug: task completed in {} tool calls when reference optimal path is {} calls ({} excess calls, {} wasted tokens, {}ms wasted latency)",
            actual_steps,
            optimal_steps,
            excess_steps,
            wasted_tokens.total_tokens(),
            wasted_duration_ms
        ))
    } else if excess_steps > 0 {
        Some(format!(
            "suboptimal path: {} tool calls (optimal: {}, excess: {})",
            actual_steps, optimal_steps, excess_steps
        ))
    } else {
        None
    };

    EfficiencyResult {
        step_efficiency,
        optimal_steps,
        actual_steps,
        max_steps,
        is_cost_latency_bug,
        excess_steps,
        wasted_tokens,
        wasted_duration_ms,
        identical_call_streaks,
        diagnostic,
    }
}

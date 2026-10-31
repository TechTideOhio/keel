use std::path::Path;

use crate::error::{KeelError, Result};
use crate::spec::{CaseSpec, KeelSpec};
use crate::step::Trajectory;
use crate::suite::SuiteEvaluationResult;

pub fn print_human_report(res: &SuiteEvaluationResult) {
    println!("=== KEEL TRAJECTORY EVALUATION SUITE ===");
    println!(
        "Suite: {} v{} | Status: {} | Score: {:.2}% (min: {:.2}%)",
        res.suite_id,
        res.suite_version,
        if res.passed { "PASS" } else { "FAIL" },
        res.overall_score * 100.0,
        res.min_suite_score * 100.0
    );
    println!(
        "Cases: {}/{} passed | Cost/Latency Bugs: {} | Total Tokens: {} | Latency: {}ms",
        res.passed_cases,
        res.total_cases,
        res.cost_latency_bugs_detected,
        res.total_tokens.total_tokens(),
        res.total_duration_ms
    );
    println!();

    println!("--- Strata Breakdown ---");
    for (name, stratum) in &res.strata {
        println!(
            "  [{}] weight: {:.2} | cases: {}/{} passed | score: {:.2}%",
            name,
            stratum.weight,
            stratum.passed_count,
            stratum.case_count,
            stratum.score * 100.0
        );
    }
    println!();

    println!("--- Case Details ---");
    for case in &res.cases {
        let status = if case.passed { "PASS" } else { "FAIL" };
        println!(
            "  * [{}] {} ({}): score={:.2}% | prec={:.2}% rec={:.2}% lcs={:.2}% | steps={}/{} (eff={:.2}%)",
            status,
            case.case_id,
            case.stratum,
            case.composite_score * 100.0,
            case.alignment.tool_precision * 100.0,
            case.alignment.tool_recall * 100.0,
            case.alignment.order_alignment * 100.0,
            case.efficiency.actual_steps,
            case.efficiency.optimal_steps,
            case.efficiency.step_efficiency * 100.0
        );

        if case.efficiency.is_cost_latency_bug {
            println!(
                "    ! COST/LATENCY BUG: {} excess steps, {} wasted tokens",
                case.efficiency.excess_steps,
                case.efficiency.wasted_tokens.total_tokens()
            );
        }

        for reason in &case.reasons {
            println!("    - {reason}");
        }
    }
}

pub fn render_mermaid_alignment(case: &CaseSpec, trajectory: &Trajectory) -> String {
    let mut out = String::from("flowchart TD\n");
    out.push_str("    subgraph Reference[\"Reference Path (Optimal)\"]\n");
    for (i, r) in case.reference_steps.iter().enumerate() {
        out.push_str(&format!(
            "        R{}[\"Step {}: {}\"]\n",
            i + 1,
            i + 1,
            r.tool_name
        ));
    }
    out.push_str("    end\n\n");

    out.push_str("    subgraph Actual[\"Actual Agent Trajectory\"]\n");
    for s in &trajectory.steps {
        let is_excess = s.step_index > case.optimal_steps;
        let style = if is_excess {
            "stroke:#ff0000,stroke-width:2px,fill:#ffebeb"
        } else {
            "stroke:#00aa00,stroke-width:1px,fill:#ebffeb"
        };
        out.push_str(&format!(
            "        A{}[\"Step {}: {}\"]:::style{}\n",
            s.step_index, s.step_index, s.tool_name, s.step_index
        ));
        out.push_str(&format!(
            "        classDef style{} {style};\n",
            s.step_index
        ));
    }
    out.push_str("    end\n");

    out
}

pub fn export_reval_cases(spec: &KeelSpec, out_dir: &Path) -> Result<Vec<String>> {
    std::fs::create_dir_all(out_dir).map_err(|e| KeelError::Io {
        path: out_dir.to_path_buf(),
        source: e,
    })?;

    let mut created_paths = Vec::new();

    for case in &spec.cases {
        let case_dir = out_dir.join(&case.id);
        std::fs::create_dir_all(&case_dir).map_err(|e| KeelError::Io {
            path: case_dir.clone(),
            source: e,
        })?;

        let case_toml_path = case_dir.join("case.toml");
        let case_toml_content = format!(
            r#"[case]
id = "{}"
title = "{}"
stratum = "{}"
severity = "{}"

[expectations]
optimal_steps = {}
max_steps = {}
"#,
            case.id, case.title, case.stratum, case.severity, case.optimal_steps, case.max_steps
        );

        std::fs::write(&case_toml_path, case_toml_content).map_err(|e| KeelError::Io {
            path: case_toml_path.clone(),
            source: e,
        })?;
        created_paths.push(case_toml_path.to_string_lossy().to_string());

        let prompt_path = case_dir.join("prompt.md");
        let prompt_content = format!(
            "# Task: {}\n\nExecute the following workflow optimally within {} tool calls:\n",
            case.title, case.optimal_steps
        );
        std::fs::write(&prompt_path, prompt_content).map_err(|e| KeelError::Io {
            path: prompt_path.clone(),
            source: e,
        })?;
        created_paths.push(prompt_path.to_string_lossy().to_string());
    }

    Ok(created_paths)
}

pub fn export_otel_spans(
    trajectory: &Trajectory,
    is_cost_latency_bug: bool,
) -> Vec<serde_json::Value> {
    use sha2::{Digest, Sha256};
    let mut trace_hasher = Sha256::new();
    trace_hasher.update(trajectory.case_id.as_deref().unwrap_or("trace").as_bytes());
    trace_hasher.update((trajectory.steps.len() as u64).to_le_bytes());
    let trace_hex = format!("{:02x}", trace_hasher.finalize());
    let trace_id = trace_hex[..32].to_string();

    let mut spans = Vec::new();
    let mut prev_span_id = String::new();

    for step in &trajectory.steps {
        let mut span_hasher = Sha256::new();
        span_hasher.update(trace_id.as_bytes());
        span_hasher.update((step.step_index as u64).to_le_bytes());
        let span_hex = format!("{:02x}", span_hasher.finalize());
        let span_id = span_hex[..16].to_string();

        let is_err = step.result.outcome != crate::step::StepOutcome::Ok
            || step.result.exit_code.map_or(false, |c| c != 0);

        let span = serde_json::json!({
            "trace_id": trace_id,
            "span_id": span_id,
            "parent_span_id": if prev_span_id.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(prev_span_id.clone()) },
            "name": step.tool_name,
            "kind": "SPAN_KIND_INTERNAL",
            "duration_ms": step.duration_ms,
            "attributes": {
                "openinference.span.kind": "tool",
                "tool.name": step.tool_name,
                "tool.parameters": step.arguments.to_string(),
                "llm.token_count.total": step.tokens.total_tokens(),
                "llm.token_count.prompt": step.tokens.input_tokens + step.tokens.cached_input_tokens,
                "llm.token_count.completion": step.tokens.output_tokens,
                "step.index": step.step_index,
                "step.outcome": format!("{:?}", step.result.outcome).to_lowercase(),
                "cost_latency_bug": is_cost_latency_bug
            },
            "status": {
                "code": if is_err { "STATUS_CODE_ERROR" } else { "STATUS_CODE_OK" },
                "message": step.result.error_signature.as_deref().unwrap_or("")
            }
        });

        prev_span_id = span_id;
        spans.push(span);
    }

    spans
}

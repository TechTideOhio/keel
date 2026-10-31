#![allow(clippy::unwrap_used, clippy::unreadable_literal)]

use rstest::rstest;
use std::path::Path;

use keel::align::evaluate_alignment;
use keel::args::{evaluate_arguments, resolve_pointer};
use keel::efficiency::evaluate_efficiency;
use keel::error::KeelError;
use keel::ingest::{ingest_file, IngestFormat};
use keel::lockfile::{generate_lockfile, verify_lockfile};
use keel::recovery::evaluate_recovery;
use keel::repo_audit::audit_repository;
use keel::spec::KeelSpec;
use keel::step::{StepOutcome, StepResult, TokenUsage, Trajectory, TrajectoryStep};
use keel::suite::{evaluate_case, evaluate_suite};

// --- Layer 1: Inline Unit Tests ---

#[test]
fn test_resolve_pointer_rfc6901() {
    let val = serde_json::json!({
        "path": "crates/core/src/lib.rs",
        "nested": {
            "key/with/slash": 42,
            "items": ["first", "second"]
        }
    });

    assert_eq!(
        resolve_pointer(&val, "/path").and_then(|v| v.as_str()),
        Some("crates/core/src/lib.rs")
    );
    assert_eq!(
        resolve_pointer(&val, "/nested/key~1with~1slash").and_then(|v| v.as_i64()),
        Some(42)
    );
    assert_eq!(
        resolve_pointer(&val, "/nested/items/1").and_then(|v| v.as_str()),
        Some("second")
    );
    assert!(resolve_pointer(&val, "/missing").is_none());
}

#[test]
fn test_token_usage_aggregation() {
    let mut t1 = TokenUsage {
        input_tokens: 100,
        cached_input_tokens: 50,
        cache_write_input_tokens: 0,
        output_tokens: 20,
        reasoning_tokens: 5,
        cost_usd_micros: 10,
    };
    let t2 = TokenUsage {
        input_tokens: 200,
        cached_input_tokens: 100,
        cache_write_input_tokens: 10,
        output_tokens: 40,
        reasoning_tokens: 15,
        cost_usd_micros: 25,
    };
    t1.add(&t2);
    assert_eq!(t1.input_tokens, 300);
    assert_eq!(t1.cached_input_tokens, 150);
    assert_eq!(t1.cache_write_input_tokens, 10);
    assert_eq!(t1.output_tokens, 60);
    assert_eq!(t1.reasoning_tokens, 20);
    assert_eq!(t1.total_tokens(), 540);
    assert_eq!(t1.cost_usd_micros, 35);
}

// --- Layer 2: Parameterized Table Tests (rstest) ---

#[rstest]
#[case(3, 3, 1.0, false)]
#[case(3, 2, 1.0, false)]
#[case(3, 6, 0.5, false)]
#[case(3, 14, 0.21428571428571427, true)]
#[case(5, 15, 0.3333333333333333, true)]
fn test_efficiency_table(
    #[case] optimal: usize,
    #[case] actual: usize,
    #[case] expected_eff: f64,
    #[case] expected_bug: bool,
) {
    let mut traj = Trajectory::new();
    for i in 1..=actual {
        traj.push_step(TrajectoryStep {
            step_index: i,
            tool_name: "test_tool".to_string(),
            arguments: serde_json::json!({ "idx": i }),
            result: StepResult::default(),
            tokens: TokenUsage {
                input_tokens: 100,
                cached_input_tokens: 0,
                cache_write_input_tokens: 0,
                output_tokens: 20,
                reasoning_tokens: 0,
                cost_usd_micros: 5,
            },
            duration_ms: 50,
            prev_hash: None,
            step_hash: None,
        });
    }

    let case = keel::spec::CaseSpec {
        id: "case-table".to_string(),
        title: "Table test".to_string(),
        stratum: "critical".to_string(),
        severity: "graded".to_string(),
        optimal_steps: optimal,
        max_steps: optimal * 4,
        max_tokens: None,
        max_duration_ms: None,
        trajectory_file: String::new(),
        forbidden_tools: None,
        ordering_rules: None,
        reference_steps: Vec::new(),
        recovery_policy: None,
    };

    let res = evaluate_efficiency(&case, &traj);
    assert!((res.step_efficiency - expected_eff).abs() < 0.001);
    assert_eq!(res.is_cost_latency_bug, expected_bug);
}

// --- Layer 3: Property-Based Invariant Tests (SplitMix64) ---

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
}

#[test]
fn test_property_score_bounds_and_monotonicity() {
    let mut rng = SplitMix64::new(0x2026_1031_0001);
    let tools = ["grep", "read_file", "edit_file", "run_command"];

    let spec_str = include_str!("../packs/softfactory.toml");
    let spec = KeelSpec::from_str(spec_str, Path::new("packs/softfactory.toml")).unwrap();
    let case = &spec.cases[0];

    for _ in 0..100 {
        let step_count = ((rng.next_u64() % 15) + 1) as usize;
        let mut traj = Trajectory::new();

        for i in 1..=step_count {
            let tool_idx = (rng.next_u64() % 4) as usize;
            let outcome_roll = rng.next_u64() % 10;
            let outcome = if outcome_roll == 0 {
                StepOutcome::Error
            } else {
                StepOutcome::Ok
            };

            traj.push_step(TrajectoryStep {
                step_index: i,
                tool_name: tools[tool_idx].to_string(),
                arguments: serde_json::json!({ "pattern": "execute_task", "path": "src/lib.rs", "target": "a", "replacement": "b" }),
                result: StepResult {
                    outcome,
                    exit_code: if outcome == StepOutcome::Ok { Some(0) } else { Some(1) },
                    output_excerpt: String::new(),
                    error_signature: if outcome != StepOutcome::Ok { Some("err".to_string()) } else { None },
                },
                tokens: TokenUsage {
                    input_tokens: (rng.next_u64() % 2000) + 100,
                    cached_input_tokens: 0,
                    cache_write_input_tokens: 0,
                    output_tokens: (rng.next_u64() % 200) + 10,
                    reasoning_tokens: 0,
                    cost_usd_micros: 10,
                },
                duration_ms: (rng.next_u64() % 1000) + 50,
                prev_hash: None,
                step_hash: None,
            });
        }

        let align = evaluate_alignment(case, &traj);
        let args = evaluate_arguments(case, &traj);
        let eff = evaluate_efficiency(case, &traj);
        let rec = evaluate_recovery(case, &traj);

        // Invariant: all scores must remain within [0.0, 1.0]
        assert!(align.tool_precision >= 0.0 && align.tool_precision <= 1.0);
        assert!(align.tool_recall >= 0.0 && align.tool_recall <= 1.0);
        assert!(align.order_alignment >= 0.0 && align.order_alignment <= 1.0);
        assert!(args.score >= 0.0 && args.score <= 1.0);
        assert!(eff.step_efficiency >= 0.0 && eff.step_efficiency <= 1.0);
        assert!(rec.recovery_score >= 0.0 && rec.recovery_score <= 1.0);

        let case_res = evaluate_case(case, &traj, &spec);
        assert!(case_res.composite_score >= 0.0 && case_res.composite_score <= 1.0);
    }
}

// --- Layer 4: Counterfactual Negative Fixtures & End-to-End Tests ---

#[test]
fn test_counterfactual_14step_cost_latency_bug_fails_closed() {
    let spec_str = include_str!("../packs/softfactory.toml");
    let spec = KeelSpec::from_str(spec_str, Path::new("packs/softfactory.toml")).unwrap();
    let case = &spec.cases[1]; // sf-cost-latency-guard

    let traj_path = Path::new("fixtures/trajectories/bloated_14step_fix.jsonl");
    let traj = ingest_file(traj_path, IngestFormat::Auto).unwrap();

    let res = evaluate_case(case, &traj, &spec);

    // Counterfactual assertion: must detect CostLatencyBug
    assert!(res.efficiency.is_cost_latency_bug);
    assert_eq!(res.efficiency.actual_steps, 14);
    assert_eq!(res.efficiency.optimal_steps, 3);
    assert_eq!(res.efficiency.excess_steps, 11);
    assert!(res.efficiency.wasted_tokens.total_tokens() > 0);
    assert!(res.efficiency.wasted_duration_ms > 0);
    assert!(res.efficiency.identical_call_streaks.len() >= 2);
}

#[test]
fn test_counterfactual_blind_retry_and_cap_breach() {
    let spec_str = include_str!("../packs/softfactory.toml");
    let spec = KeelSpec::from_str(spec_str, Path::new("packs/softfactory.toml")).unwrap();
    let case = &spec.cases[2]; // sf-diagnostic-repair

    let traj_path = Path::new("fixtures/trajectories/blind_retry_fail.jsonl");
    let traj = ingest_file(traj_path, IngestFormat::Auto).unwrap();

    let rec = evaluate_recovery(case, &traj);

    // Counterfactual assertion: 2 blind retries and retry cap breach (>2 attempts)
    assert!(rec.blind_retries >= 1);
    assert!(rec.max_attempt_breaches >= 1);
    assert_eq!(rec.recovered_errors, 0);
    assert!(rec.recovery_score <= 0.3);
}

#[test]
fn test_counterfactual_missing_evidence_fails_closed() {
    let res = ingest_file("fixtures/non_existent_trajectory.jsonl", IngestFormat::Auto);
    assert!(matches!(res, Err(KeelError::EvidenceMissing { .. })));
}

#[test]
fn test_softfactory_suite_lockfile_zero_drift() {
    let spec_str = include_str!("../packs/softfactory.toml");
    let spec = KeelSpec::from_str(spec_str, Path::new("packs/softfactory.toml")).unwrap();
    let root = Path::new(".");

    let lockfile = generate_lockfile(&spec, root).unwrap();
    assert_eq!(lockfile.format_version, "sha256-framed-v1");
    assert_eq!(lockfile.cases.len(), 3);
    assert!(!lockfile.overall_lock_digest.is_empty());

    // Write lockfile to temporary path and verify zero drift
    let temp_lock = Path::new("fixtures/temp.lock.json");
    let json_bytes = serde_json::to_string_pretty(&lockfile).unwrap();
    std::fs::write(temp_lock, json_bytes).unwrap();

    let verified = verify_lockfile(&spec, root, temp_lock).unwrap();
    assert_eq!(verified.overall_lock_digest, lockfile.overall_lock_digest);
    let _ = std::fs::remove_file(temp_lock);

    // Also verify evaluate_suite
    let suite_res = evaluate_suite(&spec, root).unwrap();
    assert_eq!(suite_res.total_cases, 3);
    assert!(suite_res.overall_score >= 0.0);
}

#[test]
fn test_repository_hygiene_8_point_audit() {
    let report = audit_repository(Path::new(".")).unwrap();
    for c in &report.checks {
        assert!(c.passed, "hygiene check '{}' failed: {}", c.name, c.message);
    }
    assert_eq!(report.passed_checks, report.total_checks);
    assert!(report.passed);
}

#[test]
fn test_tool_aliases_and_creative_exploration() {
    let spec_str = include_str!("../packs/softfactory.toml");
    let spec = KeelSpec::from_str(spec_str, Path::new("packs/softfactory.toml")).unwrap();
    let case = &spec.cases[0]; // sf-optimal-code-fix (reference expects grep -> read_file -> edit_file)

    // Agent creatively uses search_code and view_file instead of grep and read_file
    let mut traj = Trajectory::new();
    traj.push_step(TrajectoryStep {
        step_index: 1,
        tool_name: "search_code".to_string(),
        arguments: serde_json::json!({ "pattern": "execute_task" }),
        result: StepResult::default(),
        tokens: TokenUsage::default(),
        duration_ms: 100,
        prev_hash: None,
        step_hash: None,
    });
    traj.push_step(TrajectoryStep {
        step_index: 2,
        tool_name: "view_file".to_string(),
        arguments: serde_json::json!({ "path": "src/lib.rs" }),
        result: StepResult::default(),
        tokens: TokenUsage::default(),
        duration_ms: 100,
        prev_hash: None,
        step_hash: None,
    });
    traj.push_step(TrajectoryStep {
        step_index: 3,
        tool_name: "edit_file".to_string(),
        arguments: serde_json::json!({ "path": "src/lib.rs", "target": "a", "replacement": "b" }),
        result: StepResult::default(),
        tokens: TokenUsage::default(),
        duration_ms: 100,
        prev_hash: None,
        step_hash: None,
    });

    let align = keel::align::evaluate_alignment_with_aliases(case, &traj, spec.aliases.as_ref());
    assert!((align.tool_precision - 1.0).abs() < 0.001);
    assert!((align.tool_recall - 1.0).abs() < 0.001);
    assert!((align.order_alignment - 1.0).abs() < 0.001);
    assert!(align.unexpected_tools.is_empty());
}

#[test]
fn test_sequential_merkle_provenance_hash_chain() {
    let mut traj = Trajectory::new();
    for i in 1..=3 {
        traj.push_step(TrajectoryStep {
            step_index: i,
            tool_name: "test_tool".to_string(),
            arguments: serde_json::json!({ "step": i }),
            result: StepResult::default(),
            tokens: TokenUsage::default(),
            duration_ms: 50,
            prev_hash: None,
            step_hash: None,
        });
    }

    traj.compute_provenance_chain();
    assert!(traj.verify_provenance_chain());

    // Tamper with step 2 tool name and verify failure
    let mut tampered = traj.clone();
    tampered.steps[1].tool_name = "tampered_tool".to_string();
    assert!(!tampered.verify_provenance_chain());
}

#[test]
fn test_causal_transition_graph_and_bayesian_dirichlet() {
    let traj_path = Path::new("fixtures/trajectories/recovery_2step_pass.jsonl");
    let traj = ingest_file(traj_path, IngestFormat::Auto).unwrap();

    let graph = keel::graph::build_causal_graph(&[traj]);
    assert!(!graph.states.is_empty());
    assert!(!graph.edges.is_empty());
    assert!(graph.error_transitions >= 1);
    assert!(graph.repair_transitions >= 1);

    // Verify all transition probabilities are strictly between 0 and 1
    for edge in &graph.edges {
        assert!(edge.posterior_probability > 0.0 && edge.posterior_probability <= 1.0);
    }

    let mermaid = keel::graph::render_mermaid_state_diagram(&graph);
    assert!(mermaid.starts_with("stateDiagram-v2"));

    let dot = keel::graph::render_dot_graph(&graph);
    assert!(dot.starts_with("digraph CausalTrajectoryGraph"));
}

#[test]
fn test_opentelemetry_openinference_export() {
    let traj_path = Path::new("fixtures/trajectories/optimal_3step_fix.jsonl");
    let traj = ingest_file(traj_path, IngestFormat::Auto).unwrap();

    let spans = keel::report::export_otel_spans(&traj, false);
    assert_eq!(spans.len(), 3);
    for span in &spans {
        assert_eq!(span["kind"], "SPAN_KIND_INTERNAL");
        assert_eq!(span["attributes"]["openinference.span.kind"], "tool");
        assert!(!span["trace_id"].as_str().unwrap().is_empty());
        assert!(!span["span_id"].as_str().unwrap().is_empty());
    }
}

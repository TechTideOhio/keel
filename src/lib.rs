#![forbid(unsafe_code)]

pub mod align;
pub mod args;
pub mod efficiency;
pub mod envelope;
pub mod error;
pub mod graph;
pub mod ingest;
pub mod lockfile;
pub mod recovery;
pub mod repo_audit;
pub mod report;
pub mod spec;
pub mod step;
pub mod suite;

pub use align::{evaluate_alignment, evaluate_alignment_with_aliases, AlignmentResult};
pub use args::{evaluate_arguments, ArgsEvaluation};
pub use efficiency::{evaluate_efficiency, EfficiencyResult};
pub use envelope::{EnvelopeStatus, HarnessEnvelope};
pub use error::{KeelError, Result};
pub use graph::{
    build_causal_graph, render_dot_graph, render_mermaid_state_diagram, CausalTransitionGraph,
};
pub use ingest::{ingest_file, ingest_harness_run_dir, IngestFormat};
pub use lockfile::{generate_lockfile, verify_lockfile, KeelLockfile};
pub use recovery::{evaluate_recovery, RecoveryResult};
pub use repo_audit::{audit_repository, RepoAuditReport};
pub use report::export_otel_spans;
pub use spec::{CaseSpec, KeelSpec};
pub use step::{StepOutcome, StepResult, TokenUsage, Trajectory, TrajectoryStep};
pub use suite::{evaluate_case, evaluate_suite, CaseEvaluationResult, SuiteEvaluationResult};

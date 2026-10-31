#![forbid(unsafe_code)]

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

use keel::envelope::HarnessEnvelope;
use keel::ingest::{ingest_file, ingest_harness_run_dir, IngestFormat};
use keel::lockfile::{generate_lockfile, verify_lockfile};
use keel::repo_audit::audit_repository;
use keel::report::{export_reval_cases, print_human_report, render_mermaid_alignment};
use keel::spec::KeelSpec;
use keel::step::{StepOutcome, StepResult, TokenUsage, TrajectoryStep};
use keel::suite::{evaluate_case, evaluate_suite};

#[derive(Parser, Debug)]
#[command(
    name = "keel",
    about = "TideOS Eval Kit (Tool 6): Agent trajectory evaluations - tool precision, recall, sequence alignment, argument correctness, step efficiency, and error recovery discipline.",
    version = "0.1.0"
)]
struct Cli {
    #[arg(long, global = true, help = "Emit machine-readable JSON output")]
    json: bool,

    #[arg(
        long,
        global = true,
        default_value_t = true,
        help = "Emit terminal audio alert \\x07 on cost/latency bug"
    )]
    bell: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    #[command(about = "Initialize default trajectory evaluation suite")]
    Init(InitArgs),

    #[command(about = "Append a step to a live trajectory trace")]
    Log(LogArgs),

    #[command(about = "Score a single trajectory against a reference path")]
    Score(ScoreArgs),

    #[command(about = "Run full stratified trajectory evaluation suite")]
    Check(CheckArgs),

    #[command(about = "Ingest and normalize raw agent logs into canonical trajectory format")]
    Ingest(IngestArgs),

    #[command(about = "Compare two trajectories head-to-head")]
    Compare(CompareArgs),

    #[command(about = "Audit live harness runs for trajectory efficiency and retry discipline")]
    Harness(HarnessArgs),

    #[command(about = "Audit repository hygiene and CI gates")]
    Repo(RepoArgs),

    #[command(about = "Lock suite into SHA-256 cryptographic lockfile")]
    Lock(LockArgs),

    #[command(about = "Verify zero cryptographic drift against lockfile")]
    Verify(VerifyArgs),

    #[command(about = "Export trajectory suite to reval cases, OpenTelemetry spans, or Mermaid")]
    Export(ExportArgs),

    #[command(about = "Generate causal state transition probability graph with Bayesian updates")]
    Graph(GraphArgs),
}

#[derive(Args, Debug)]
struct InitArgs {
    #[arg(long, default_value = "softfactory", help = "Pack name")]
    pack: String,

    #[arg(long, default_value = "keel.toml", help = "Output TOML path")]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct LogArgs {
    #[arg(long, help = "Trajectory JSONL file to append to")]
    trace: PathBuf,

    #[arg(long, help = "Tool name executed")]
    step_tool: String,

    #[arg(long, help = "Tool arguments as JSON string")]
    args_json: String,

    #[arg(
        long,
        default_value = "ok",
        help = "Outcome: ok, error, timeout, blocked"
    )]
    outcome: String,

    #[arg(long, help = "Exit code if applicable")]
    exit_code: Option<i32>,

    #[arg(long, default_value_t = 0, help = "Input tokens")]
    input_tokens: u64,

    #[arg(long, default_value_t = 0, help = "Output tokens")]
    output_tokens: u64,

    #[arg(long, default_value_t = 0, help = "Duration in milliseconds")]
    duration_ms: u64,
}

#[derive(Args, Debug)]
struct ScoreArgs {
    #[arg(long, help = "Path to reference specification TOML")]
    reference: PathBuf,

    #[arg(long, help = "Path to trajectory JSONL")]
    trajectory: PathBuf,

    #[arg(long, help = "Case ID within reference specification")]
    case: Option<String>,
}

#[derive(Args, Debug)]
struct CheckArgs {
    #[arg(long, default_value = "keel.toml", help = "Path to suite TOML")]
    suite: PathBuf,

    #[arg(long, default_value = ".", help = "Root directory for relative paths")]
    root: PathBuf,

    #[arg(long, help = "Optional lockfile to verify")]
    lock: Option<PathBuf>,

    #[arg(long, help = "Write proof bundle to file")]
    write_proof: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct IngestArgs {
    #[arg(long, help = "Input log or run directory")]
    input: PathBuf,

    #[arg(
        long,
        default_value = "auto",
        help = "Format: codex, claude, harness, auto"
    )]
    format: String,

    #[arg(long, help = "Output trajectory JSONL")]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct CompareArgs {
    #[arg(long, help = "Baseline trajectory JSONL (e.g. optimal run)")]
    baseline: PathBuf,

    #[arg(long, help = "Candidate trajectory JSONL (e.g. bloated run)")]
    candidate: PathBuf,

    #[arg(long, help = "Optional reference TOML specification")]
    reference: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct HarnessArgs {
    #[arg(
        long,
        default_value = "Tools/agent-harness/runs",
        help = "Directory containing harness runs"
    )]
    runs_dir: PathBuf,
}

#[derive(Args, Debug)]
struct RepoArgs {
    #[arg(default_value = ".", help = "Path to repository root")]
    path: PathBuf,

    #[arg(long, default_value = "softfactory", help = "Hygiene profile")]
    profile: String,
}

#[derive(Args, Debug)]
struct LockArgs {
    #[arg(long, default_value = "keel.toml", help = "Path to suite TOML")]
    suite: PathBuf,

    #[arg(long, default_value = ".", help = "Root directory for relative paths")]
    root: PathBuf,

    #[arg(long, default_value = "keel.lock.json", help = "Output lockfile")]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct VerifyArgs {
    #[arg(long, default_value = "keel.toml", help = "Path to suite TOML")]
    suite: PathBuf,

    #[arg(long, default_value = ".", help = "Root directory for relative paths")]
    root: PathBuf,

    #[arg(long, default_value = "keel.lock.json", help = "Lockfile to verify")]
    lock: PathBuf,
}

#[derive(Args, Debug)]
struct ExportArgs {
    #[arg(long, default_value = "keel.toml", help = "Path to suite TOML")]
    suite: PathBuf,

    #[arg(long, default_value = ".", help = "Root directory for relative paths")]
    root: PathBuf,

    #[arg(long, default_value = "mermaid", help = "Format: mermaid, reval-cases")]
    as_format: String,

    #[arg(
        long,
        default_value = "evals/cases",
        help = "Output directory for export"
    )]
    out: PathBuf,
}

#[derive(Args, Debug)]
struct GraphArgs {
    #[arg(long, help = "Path to trajectory JSONL")]
    trajectory: PathBuf,

    #[arg(long, default_value = "mermaid", help = "Format: mermaid, dot, json")]
    format: String,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("Error: {err:?}");
            ExitCode::from(2)
        }
    }
}

fn run(cli: &Cli) -> anyhow::Result<ExitCode> {
    match &cli.command {
        Commands::Init(args) => handle_init(args, cli.json),
        Commands::Log(args) => handle_log(args, cli.json),
        Commands::Score(args) => handle_score(args, cli.json, cli.bell),
        Commands::Check(args) => handle_check(args, cli.json, cli.bell),
        Commands::Ingest(args) => handle_ingest(args, cli.json),
        Commands::Compare(args) => handle_compare(args, cli.json, cli.bell),
        Commands::Harness(args) => handle_harness(args, cli.json),
        Commands::Repo(args) => handle_repo(args, cli.json),
        Commands::Lock(args) => handle_lock(args, cli.json),
        Commands::Verify(args) => handle_verify(args, cli.json),
        Commands::Export(args) => handle_export(args, cli.json),
        Commands::Graph(args) => handle_graph(args, cli.json),
    }
}

fn handle_init(args: &InitArgs, json: bool) -> anyhow::Result<ExitCode> {
    let starter_pack = include_str!("../packs/softfactory.toml");
    if let Some(parent) = args.out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&args.out, starter_pack)
        .with_context(|| format!("failed to write {}", args.out.display()))?;

    if json {
        HarnessEnvelope::success(
            format!("initialized keel suite at {}", args.out.display()),
            serde_json::json!({ "path": args.out.to_string_lossy(), "pack": args.pack }),
        )
        .with_artifact(args.out.to_string_lossy().to_string())
        .print_json();
    } else {
        println!("Initialized keel suite at {}", args.out.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_log(args: &LogArgs, json: bool) -> anyhow::Result<ExitCode> {
    let outcome = match args.outcome.to_ascii_lowercase().as_str() {
        "error" => StepOutcome::Error,
        "timeout" => StepOutcome::Timeout,
        "blocked" => StepOutcome::Blocked,
        _ => StepOutcome::Ok,
    };

    let arguments: serde_json::Value = serde_json::from_str(&args.args_json)
        .with_context(|| format!("invalid JSON in --args-json: {}", args.args_json))?;

    let step = TrajectoryStep {
        step_index: 0,
        tool_name: args.step_tool.clone(),
        arguments,
        result: StepResult {
            outcome,
            exit_code: args.exit_code,
            output_excerpt: String::new(),
            error_signature: if outcome != StepOutcome::Ok {
                Some("step_failed".to_string())
            } else {
                None
            },
        },
        tokens: TokenUsage {
            input_tokens: args.input_tokens,
            cached_input_tokens: 0,
            cache_write_input_tokens: 0,
            output_tokens: args.output_tokens,
            reasoning_tokens: 0,
            cost_usd_micros: 0,
        },
        duration_ms: args.duration_ms,
        prev_hash: None,
        step_hash: None,
    };

    if let Some(parent) = args.trace.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&args.trace)?;
    let serialized = serde_json::to_string(&step)?;
    writeln!(file, "{serialized}")?;

    if json {
        HarnessEnvelope::success(
            format!("appended step to {}", args.trace.display()),
            serde_json::json!({ "step": step }),
        )
        .with_artifact(args.trace.to_string_lossy().to_string())
        .print_json();
    } else {
        println!("Appended step to {}", args.trace.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_score(args: &ScoreArgs, json: bool, bell: bool) -> anyhow::Result<ExitCode> {
    let spec = KeelSpec::from_file(&args.reference)?;
    let trajectory = ingest_file(&args.trajectory, IngestFormat::Auto)?;

    let case = if let Some(ref cid) = args.case {
        spec.cases
            .iter()
            .find(|c| &c.id == cid)
            .with_context(|| format!("case '{cid}' not found in {}", args.reference.display()))?
    } else {
        spec.cases
            .first()
            .with_context(|| "no cases declared in specification")?
    };

    let result = evaluate_case(case, &trajectory, &spec);
    let passed = result.passed;

    if json {
        let envelope = if passed {
            HarnessEnvelope::success(
                format!(
                    "trajectory scored {:.2}% (passed)",
                    result.composite_score * 100.0
                ),
                &result,
            )
        } else {
            HarnessEnvelope::error(
                format!(
                    "trajectory scored {:.2}% (failed)",
                    result.composite_score * 100.0
                ),
                &result,
            )
        };
        envelope.print_json();
    } else {
        if result.efficiency.is_cost_latency_bug && bell {
            print!("\x07");
        }
        println!("=== CASE SCORE: {} ===", case.id);
        println!(
            "Score: {:.2}% | Status: {}",
            result.composite_score * 100.0,
            if passed { "PASS" } else { "FAIL" }
        );
        println!(
            "Precision: {:.2}% | Recall: {:.2}% | LCS Alignment: {:.2}%",
            result.alignment.tool_precision * 100.0,
            result.alignment.tool_recall * 100.0,
            result.alignment.order_alignment * 100.0
        );
        println!(
            "Args Score: {:.2}% ({}/{} checks)",
            result.arguments.score * 100.0,
            result.arguments.passed_checks,
            result.arguments.total_checks
        );
        println!(
            "Efficiency: {:.2}% ({}/{} steps)",
            result.efficiency.step_efficiency * 100.0,
            result.efficiency.actual_steps,
            result.efficiency.optimal_steps
        );
        println!(
            "Recovery Score: {:.2}% ({} errors)",
            result.recovery.recovery_score * 100.0,
            result.recovery.total_errors
        );
        if result.efficiency.is_cost_latency_bug {
            println!(
                "! COST/LATENCY BUG: {}",
                result.efficiency.diagnostic.as_deref().unwrap_or("")
            );
        }
        for reason in &result.reasons {
            println!("  - {reason}");
        }
    }

    if passed {
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::from(1))
    }
}

fn handle_check(args: &CheckArgs, json: bool, bell: bool) -> anyhow::Result<ExitCode> {
    let spec = KeelSpec::from_file(&args.suite)?;

    if let Some(ref lock_path) = args.lock {
        verify_lockfile(&spec, &args.root, lock_path)
            .with_context(|| "lockfile verification failed")?;
    }

    let result = evaluate_suite(&spec, &args.root)?;

    if let Some(ref proof_path) = args.write_proof {
        let proof_json = serde_json::to_string_pretty(&result)?;
        std::fs::write(proof_path, proof_json)?;
    }

    let passed = result.passed;

    if json {
        let envelope = if passed {
            HarnessEnvelope::success(
                format!(
                    "suite {} passed: {:.2}% (min: {:.2}%)",
                    result.suite_id,
                    result.overall_score * 100.0,
                    result.min_suite_score * 100.0
                ),
                &result,
            )
        } else {
            HarnessEnvelope::error(
                format!(
                    "suite {} failed: {:.2}% (min: {:.2}%)",
                    result.suite_id,
                    result.overall_score * 100.0,
                    result.min_suite_score * 100.0
                ),
                &result,
            )
        };
        envelope.print_json();
    } else {
        if result.cost_latency_bugs_detected > 0 && bell {
            print!("\x07");
        }
        print_human_report(&result);
    }

    if passed {
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::from(1))
    }
}

fn handle_ingest(args: &IngestArgs, json: bool) -> anyhow::Result<ExitCode> {
    let format = IngestFormat::parse(&args.format);
    let trajectory = ingest_file(&args.input, format)?;

    if let Some(parent) = args.out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    use std::io::Write;
    let mut file = std::fs::File::create(&args.out)?;
    for step in &trajectory.steps {
        let s = serde_json::to_string(step)?;
        writeln!(file, "{s}")?;
    }

    if json {
        HarnessEnvelope::success(
            format!(
                "ingested {} steps to {}",
                trajectory.steps.len(),
                args.out.display()
            ),
            serde_json::json!({
                "steps": trajectory.steps.len(),
                "out": args.out.to_string_lossy(),
                "total_tokens": trajectory.total_tokens(),
                "duration_ms": trajectory.total_duration_ms()
            }),
        )
        .with_artifact(args.out.to_string_lossy().to_string())
        .print_json();
    } else {
        println!(
            "Ingested {} steps into {}",
            trajectory.steps.len(),
            args.out.display()
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_compare(args: &CompareArgs, json: bool, bell: bool) -> anyhow::Result<ExitCode> {
    let base = ingest_file(&args.baseline, IngestFormat::Auto)?;
    let cand = ingest_file(&args.candidate, IngestFormat::Auto)?;

    let base_steps = base.steps.len();
    let cand_steps = cand.steps.len();
    let excess_steps = cand_steps.saturating_sub(base_steps);

    let base_tokens = base.total_tokens();
    let cand_tokens = cand.total_tokens();
    let wasted_tokens = cand_tokens
        .total_tokens()
        .saturating_sub(base_tokens.total_tokens());

    let base_dur = base.total_duration_ms();
    let cand_dur = cand.total_duration_ms();
    let wasted_dur = cand_dur.saturating_sub(base_dur);

    let is_cost_latency_bug = (cand_steps >= base_steps.saturating_mul(3) && cand_steps > 3)
        || (base_steps <= 3 && cand_steps >= 10);

    let data = serde_json::json!({
        "baseline_steps": base_steps,
        "candidate_steps": cand_steps,
        "excess_steps": excess_steps,
        "baseline_tokens": base_tokens.total_tokens(),
        "candidate_tokens": cand_tokens.total_tokens(),
        "wasted_tokens": wasted_tokens,
        "baseline_duration_ms": base_dur,
        "candidate_duration_ms": cand_dur,
        "wasted_duration_ms": wasted_dur,
        "is_cost_latency_bug": is_cost_latency_bug
    });

    if json {
        HarnessEnvelope::success("trajectory comparison completed", data).print_json();
    } else {
        if is_cost_latency_bug && bell {
            print!("\x07");
        }
        println!("=== TRAJECTORY COMPARISON ===");
        println!(
            "Baseline:  {} steps | {} tokens | {}ms",
            base_steps,
            base_tokens.total_tokens(),
            base_dur
        );
        println!(
            "Candidate: {} steps | {} tokens | {}ms",
            cand_steps,
            cand_tokens.total_tokens(),
            cand_dur
        );
        println!(
            "Delta:     +{} steps | +{} tokens | +{}ms",
            excess_steps, wasted_tokens, wasted_dur
        );
        if is_cost_latency_bug {
            println!(
                "! COST AND LATENCY BUG DETECTED: candidate took {} calls vs baseline {} calls",
                cand_steps, base_steps
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_harness(args: &HarnessArgs, json: bool) -> anyhow::Result<ExitCode> {
    if !args.runs_dir.exists() {
        return Err(anyhow::anyhow!(
            "runs directory {} does not exist",
            args.runs_dir.display()
        ));
    }

    let mut audited_runs = 0usize;
    let mut cost_latency_bugs = 0usize;
    let mut run_summaries = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&args.runs_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Ok(traj) = ingest_harness_run_dir(&path) {
                    audited_runs += 1;
                    let steps = traj.steps.len();
                    let is_bug = steps >= 14;
                    if is_bug {
                        cost_latency_bugs += 1;
                    }
                    run_summaries.push(serde_json::json!({
                        "run": path.file_name().unwrap_or_default().to_string_lossy(),
                        "steps": steps,
                        "cost_latency_bug": is_bug,
                        "tokens": traj.total_tokens().total_tokens()
                    }));
                }
            }
        }
    }

    let data = serde_json::json!({
        "runs_audited": audited_runs,
        "cost_latency_bugs": cost_latency_bugs,
        "runs": run_summaries
    });

    if json {
        HarnessEnvelope::success(
            format!("audited {audited_runs} harness runs ({cost_latency_bugs} bugs)"),
            data,
        )
        .print_json();
    } else {
        println!(
            "Audited {} harness runs: {} cost/latency bugs found",
            audited_runs, cost_latency_bugs
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_repo(args: &RepoArgs, json: bool) -> anyhow::Result<ExitCode> {
    let report = audit_repository(&args.path)?;
    let passed = report.passed;

    if json {
        let env = if passed {
            HarnessEnvelope::success(
                format!(
                    "repo audit passed: {}/{} checks",
                    report.passed_checks, report.total_checks
                ),
                &report,
            )
        } else {
            HarnessEnvelope::error(
                format!(
                    "repo audit failed: {}/{} checks",
                    report.passed_checks, report.total_checks
                ),
                &report,
            )
        };
        env.print_json();
    } else {
        println!("=== REPO AUDIT: {} ===", report.repo_path);
        println!(
            "Passed: {}/{} checks",
            report.passed_checks, report.total_checks
        );
        for c in &report.checks {
            let mark = if c.passed { "OK" } else { "FAIL" };
            println!("  [{mark}] {}: {}", c.name, c.message);
        }
    }

    if passed {
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::from(1))
    }
}

fn handle_lock(args: &LockArgs, json: bool) -> anyhow::Result<ExitCode> {
    let spec = KeelSpec::from_file(&args.suite)?;
    let root = &args.root;
    let lockfile = generate_lockfile(&spec, root)?;

    let json_bytes = serde_json::to_string_pretty(&lockfile)?;
    std::fs::write(&args.out, json_bytes)?;

    if json {
        HarnessEnvelope::success(
            format!("locked suite to {}", args.out.display()),
            serde_json::json!({ "lockfile": args.out.to_string_lossy(), "digest": lockfile.overall_lock_digest }),
        )
        .with_artifact(args.out.to_string_lossy().to_string())
        .print_json();
    } else {
        println!(
            "Locked suite to {} (digest: {})",
            args.out.display(),
            lockfile.overall_lock_digest
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_verify(args: &VerifyArgs, json: bool) -> anyhow::Result<ExitCode> {
    let spec = KeelSpec::from_file(&args.suite)?;
    let root = &args.root;
    let lockfile = verify_lockfile(&spec, root, &args.lock)?;

    if json {
        HarnessEnvelope::success(
            format!("lockfile verified: {}", lockfile.overall_lock_digest),
            &lockfile,
        )
        .print_json();
    } else {
        println!(
            "Lockfile verified zero drift: {}",
            lockfile.overall_lock_digest
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_export(args: &ExportArgs, json: bool) -> anyhow::Result<ExitCode> {
    let spec = KeelSpec::from_file(&args.suite)?;
    let root = &args.root;
    let format = args.as_format.to_ascii_lowercase();

    if format == "reval-cases" {
        let created = export_reval_cases(&spec, &args.out)?;
        if json {
            HarnessEnvelope::success(
                format!("exported {} reval cases", created.len()),
                serde_json::json!({ "paths": created }),
            )
            .print_json();
        } else {
            println!(
                "Exported {} reval case files to {}",
                created.len(),
                args.out.display()
            );
        }
    } else if format == "otel" || format == "openinference" {
        let mut all_spans = Vec::new();
        for case in &spec.cases {
            let traj_path = spec.resolve_trajectory_path(case, root);
            if let Ok(traj) = ingest_file(&traj_path, IngestFormat::Auto) {
                let eff = keel::efficiency::evaluate_efficiency(case, &traj);
                let spans = keel::report::export_otel_spans(&traj, eff.is_cost_latency_bug);
                all_spans.extend(spans);
            }
        }
        if json {
            HarnessEnvelope::success(
                format!("exported {} otel spans", all_spans.len()),
                &all_spans,
            )
            .print_json();
        } else {
            let serialized = serde_json::to_string_pretty(&all_spans)?;
            println!("{serialized}");
        }
    } else {
        // Mermaid export
        let mut mermaid_diagrams = Vec::new();
        for case in &spec.cases {
            let traj_path = spec.resolve_trajectory_path(case, root);
            if let Ok(traj) = ingest_file(&traj_path, IngestFormat::Auto) {
                let diagram = render_mermaid_alignment(case, &traj);
                mermaid_diagrams.push(serde_json::json!({
                    "case_id": case.id,
                    "diagram": diagram
                }));
                if !json {
                    println!("=== MERMAID: {} ===", case.id);
                    println!("{diagram}\n");
                }
            }
        }
        if json {
            HarnessEnvelope::success("rendered mermaid diagrams", mermaid_diagrams).print_json();
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn handle_graph(args: &GraphArgs, json: bool) -> anyhow::Result<ExitCode> {
    let traj = ingest_file(&args.trajectory, IngestFormat::Auto)?;
    let graph = keel::graph::build_causal_graph(&[traj]);

    match args.format.to_ascii_lowercase().as_str() {
        "dot" => {
            let dot = keel::graph::render_dot_graph(&graph);
            println!("{dot}");
        }
        "json" => {
            HarnessEnvelope::success("causal transition graph", &graph).print_json();
        }
        _ => {
            let mermaid = keel::graph::render_mermaid_state_diagram(&graph);
            if json {
                HarnessEnvelope::success(
                    "causal transition graph",
                    serde_json::json!({ "mermaid": mermaid, "graph": graph }),
                )
                .print_json();
            } else {
                println!("=== CAUSAL TRANSITION GRAPH (MERMAID) ===");
                println!("{mermaid}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

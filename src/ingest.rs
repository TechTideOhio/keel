use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use crate::error::{KeelError, Result};
use crate::step::{StepOutcome, StepResult, TokenUsage, Trajectory, TrajectoryStep};

pub enum IngestFormat {
    Native,
    Codex,
    Claude,
    Harness,
    Auto,
}

impl IngestFormat {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "codex" => Self::Codex,
            "claude" => Self::Claude,
            "harness" => Self::Harness,
            "native" => Self::Native,
            _ => Self::Auto,
        }
    }
}

pub fn ingest_file(path: impl AsRef<Path>, format: IngestFormat) -> Result<Trajectory> {
    let p = path.as_ref();
    if !p.exists() {
        return Err(KeelError::EvidenceMissing {
            path: p.to_path_buf(),
            reason: "trajectory file does not exist".to_string(),
        });
    }

    if p.is_dir() {
        return ingest_harness_run_dir(p);
    }

    let file = File::open(p).map_err(|e| KeelError::Io {
        path: p.to_path_buf(),
        source: e,
    })?;
    let reader = BufReader::new(file);

    let resolved_format = match format {
        IngestFormat::Auto => detect_format(p, &reader),
        other => other,
    };

    match resolved_format {
        IngestFormat::Native => ingest_native(p),
        IngestFormat::Codex => ingest_codex_stream(p),
        IngestFormat::Claude => ingest_claude_stream(p),
        IngestFormat::Harness => ingest_harness_run_dir(p),
        IngestFormat::Auto => ingest_native(p),
    }
}

fn detect_format(path: &Path, _reader: &BufReader<File>) -> IngestFormat {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if file_name == "result.json" || path.is_dir() {
        return IngestFormat::Harness;
    }
    // Read first few lines
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file);
        let mut first_line = String::new();
        if reader.read_line(&mut first_line).is_ok() {
            if first_line.contains("\"tool_name\"") && first_line.contains("\"step_index\"") {
                return IngestFormat::Native;
            }
            if first_line.contains("\"thread.started\"")
                || first_line.contains("\"item.completed\"")
            {
                return IngestFormat::Codex;
            }
            if first_line.contains("\"tool_use\"") || first_line.contains("\"isSidechain\"") {
                return IngestFormat::Claude;
            }
        }
    }
    IngestFormat::Native
}

pub fn ingest_native(path: &Path) -> Result<Trajectory> {
    let file = File::open(path).map_err(|e| KeelError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let reader = BufReader::new(file);
    let mut trajectory = Trajectory::new();

    for (line_no, line_res) in reader.lines().enumerate() {
        let line = line_res.map_err(|e| KeelError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let step: TrajectoryStep =
            serde_json::from_str(trimmed).map_err(|e| KeelError::JsonParse {
                path: path.to_path_buf(),
                message: format!("line {}: {e}", line_no + 1),
            })?;
        trajectory.push_step(step);
    }

    Ok(trajectory)
}

pub fn ingest_codex_stream(path: &Path) -> Result<Trajectory> {
    let file = File::open(path).map_err(|e| KeelError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let reader = BufReader::new(file);
    let mut trajectory = Trajectory::new();
    let mut latest_usage = TokenUsage::default();

    for line_res in reader.lines() {
        let line = line_res.map_err(|e| KeelError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let event_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if event_type == "turn.completed" {
                if let Some(usage) = val.get("usage") {
                    latest_usage.input_tokens = usage
                        .get("input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    latest_usage.cached_input_tokens = usage
                        .get("cached_input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    latest_usage.output_tokens = usage
                        .get("output_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    latest_usage.reasoning_tokens = usage
                        .get("reasoning_output_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                }
            } else if event_type == "item.completed" {
                if let Some(item) = val.get("item") {
                    let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if item_type == "command_execution"
                        || item_type == "mcp_tool_call"
                        || item_type == "file_change"
                    {
                        let tool_name = if item_type == "command_execution" {
                            "run_command".to_string()
                        } else if item_type == "file_change" {
                            "edit_file".to_string()
                        } else {
                            item.get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("mcp_tool")
                                .to_string()
                        };

                        let arguments = item.get("command").map_or_else(
                            || {
                                item.get("arguments")
                                    .cloned()
                                    .unwrap_or_else(|| serde_json::json!({}))
                            },
                            |cmd| serde_json::json!({ "command": cmd }),
                        );

                        let exit_code = item
                            .get("exit_code")
                            .and_then(|v| v.as_i64())
                            .map(|c| c as i32);
                        let outcome = if exit_code.unwrap_or(0) == 0 {
                            StepOutcome::Ok
                        } else {
                            StepOutcome::Error
                        };

                        let excerpt = item
                            .get("aggregated_output")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .chars()
                            .take(200)
                            .collect();

                        let step = TrajectoryStep {
                            step_index: trajectory.steps.len() + 1,
                            tool_name,
                            arguments,
                            result: StepResult {
                                outcome,
                                exit_code,
                                output_excerpt: excerpt,
                                error_signature: if outcome != StepOutcome::Ok {
                                    Some("command_exit_nonzero".to_string())
                                } else {
                                    None
                                },
                            },
                            tokens: latest_usage,
                            duration_ms: 500,
                            prev_hash: None,
                            step_hash: None,
                        };
                        trajectory.push_step(step);
                    }
                }
            }
        }
    }

    Ok(trajectory)
}

pub fn ingest_claude_stream(path: &Path) -> Result<Trajectory> {
    let file = File::open(path).map_err(|e| KeelError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let reader = BufReader::new(file);
    let mut trajectory = Trajectory::new();

    for line_res in reader.lines() {
        let line = line_res.map_err(|e| KeelError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(msg) = val.get("message") {
                if let Some(content) = msg.get("content").and_then(|v| v.as_array()) {
                    for item in content {
                        let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                        if item_type == "tool_use" {
                            let tool_name = item
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unknown")
                                .to_string();
                            let arguments = item
                                .get("input")
                                .cloned()
                                .unwrap_or_else(|| serde_json::json!({}));

                            let step = TrajectoryStep {
                                step_index: trajectory.steps.len() + 1,
                                tool_name,
                                arguments,
                                result: StepResult::default(),
                                tokens: TokenUsage::default(),
                                duration_ms: 300,
                                prev_hash: None,
                                step_hash: None,
                            };
                            trajectory.push_step(step);
                        }
                    }
                }
            }
        }
    }

    Ok(trajectory)
}

pub fn ingest_harness_run_dir(path: &Path) -> Result<Trajectory> {
    let result_file = if path.is_file() {
        path.to_path_buf()
    } else {
        path.join("result.json")
    };

    if !result_file.exists() {
        return Err(KeelError::EvidenceMissing {
            path: result_file,
            reason: "missing result.json in harness run directory".to_string(),
        });
    }

    let content = std::fs::read_to_string(&result_file).map_err(|e| KeelError::Io {
        path: result_file.clone(),
        source: e,
    })?;
    let val: serde_json::Value =
        serde_json::from_str(&content).map_err(|e| KeelError::JsonParse {
            path: result_file.clone(),
            message: e.to_string(),
        })?;

    let mut trajectory = Trajectory::new();
    trajectory.agent_id = val.get("agent").and_then(|v| v.as_str()).map(String::from);
    trajectory.session_id = val
        .get("sessionId")
        .and_then(|v| v.as_str())
        .map(String::from);

    let tool_count = val
        .get("toolItems")
        .or_else(|| val.get("numTurns"))
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as usize;

    let exit_code = val
        .get("exitCode")
        .and_then(|v| v.as_i64())
        .map(|c| c as i32);
    let outcome = if exit_code.unwrap_or(0) == 0 {
        StepOutcome::Ok
    } else {
        StepOutcome::Error
    };

    let mut usage = TokenUsage::default();
    if let Some(u) = val.get("usage") {
        usage.input_tokens = u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        usage.cached_input_tokens = u
            .get("cached_input_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        usage.output_tokens = u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
        usage.reasoning_tokens = u
            .get("reasoning_output_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
    }

    let duration_ms = val
        .get("durationMs")
        .and_then(|v| v.as_u64())
        .unwrap_or(1000);

    for i in 1..=tool_count {
        trajectory.push_step(TrajectoryStep {
            step_index: i,
            tool_name: if i == tool_count {
                "finish".to_string()
            } else {
                "harness_step".to_string()
            },
            arguments: serde_json::json!({ "turn": i }),
            result: StepResult {
                outcome: if i == tool_count {
                    outcome
                } else {
                    StepOutcome::Ok
                },
                exit_code: if i == tool_count { exit_code } else { Some(0) },
                output_excerpt: String::new(),
                error_signature: None,
            },
            tokens: usage,
            duration_ms: duration_ms / (tool_count as u64).max(1),
            prev_hash: None,
            step_hash: None,
        });
    }

    Ok(trajectory)
}

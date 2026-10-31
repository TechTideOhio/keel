use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepOutcome {
    Ok,
    Error,
    Timeout,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepResult {
    pub outcome: StepOutcome,
    pub exit_code: Option<i32>,
    pub output_excerpt: String,
    pub error_signature: Option<String>,
}

impl Default for StepResult {
    fn default() -> Self {
        Self {
            outcome: StepOutcome::Ok,
            exit_code: Some(0),
            output_excerpt: String::new(),
            error_signature: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_write_input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub cost_usd_micros: u64,
}

impl TokenUsage {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cached_input_tokens)
            .saturating_add(self.cache_write_input_tokens)
            .saturating_add(self.output_tokens)
            .saturating_add(self.reasoning_tokens)
    }

    pub fn add(&mut self, other: &TokenUsage) {
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.cached_input_tokens = self
            .cached_input_tokens
            .saturating_add(other.cached_input_tokens);
        self.cache_write_input_tokens = self
            .cache_write_input_tokens
            .saturating_add(other.cache_write_input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.reasoning_tokens = self.reasoning_tokens.saturating_add(other.reasoning_tokens);
        self.cost_usd_micros = self.cost_usd_micros.saturating_add(other.cost_usd_micros);
    }
}

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrajectoryStep {
    pub step_index: usize,
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub result: StepResult,
    pub tokens: TokenUsage,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_hash: Option<String>,
}

impl TrajectoryStep {
    pub fn calculate_hash(&self, prev_hash: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(prev_hash.as_bytes());
        hasher.update((self.step_index as u64).to_le_bytes());
        hasher.update(self.tool_name.as_bytes());
        hasher.update(self.arguments.to_string().as_bytes());
        hasher.update(self.result.output_excerpt.as_bytes());
        let outcome_byte: u8 = match self.result.outcome {
            StepOutcome::Ok => 0,
            StepOutcome::Error => 1,
            StepOutcome::Timeout => 2,
            StepOutcome::Blocked => 3,
        };
        hasher.update([outcome_byte]);
        let digest = hasher.finalize();
        let mut s = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(s, "{b:02x}");
        }
        s
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trajectory {
    pub case_id: Option<String>,
    pub agent_id: Option<String>,
    pub session_id: Option<String>,
    pub steps: Vec<TrajectoryStep>,
}

impl Trajectory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_step(&mut self, mut step: TrajectoryStep) {
        if step.step_index == 0 {
            step.step_index = self.steps.len() + 1;
        }
        self.steps.push(step);
    }

    pub fn total_tokens(&self) -> TokenUsage {
        let mut total = TokenUsage::default();
        for step in &self.steps {
            total.add(&step.tokens);
        }
        total
    }

    pub fn total_duration_ms(&self) -> u64 {
        self.steps
            .iter()
            .map(|s| s.duration_ms)
            .fold(0, u64::saturating_add)
    }

    pub fn step_count(&self) -> usize {
        self.steps.len()
    }

    pub fn compute_provenance_chain(&mut self) {
        let mut prev =
            "0000000000000000000000000000000000000000000000000000000000000000".to_string();
        for step in &mut self.steps {
            step.prev_hash = Some(prev.clone());
            let current_hash = step.calculate_hash(&prev);
            step.step_hash = Some(current_hash.clone());
            prev = current_hash;
        }
    }

    pub fn verify_provenance_chain(&self) -> bool {
        let mut prev =
            "0000000000000000000000000000000000000000000000000000000000000000".to_string();
        for step in &self.steps {
            if let (Some(ref p), Some(ref h)) = (&step.prev_hash, &step.step_hash) {
                if p != &prev {
                    return false;
                }
                let expected = step.calculate_hash(&prev);
                if h != &expected {
                    return false;
                }
                prev = h.clone();
            } else {
                return false;
            }
        }
        true
    }

    pub fn error_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| {
                matches!(
                    s.result.outcome,
                    StepOutcome::Error | StepOutcome::Timeout | StepOutcome::Blocked
                ) || s.result.exit_code.map_or(false, |c| c != 0)
            })
            .count()
    }
}

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::step::{StepOutcome, Trajectory};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TrajectoryState {
    Start,
    Tool(String),
    Error(String),
    Repair(String),
    Terminal(String),
}

impl TrajectoryState {
    pub fn label(&self) -> String {
        match self {
            Self::Start => "START".to_string(),
            Self::Tool(t) => format!("Tool:{t}"),
            Self::Error(e) => format!("Error:{e}"),
            Self::Repair(t) => format!("Repair:{t}"),
            Self::Terminal(o) => format!("Terminal:{o}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionEdge {
    pub from: String,
    pub to: String,
    pub count: usize,
    pub posterior_probability: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CausalTransitionGraph {
    pub states: Vec<String>,
    pub edges: Vec<TransitionEdge>,
    pub total_transitions: usize,
    pub error_transitions: usize,
    pub repair_transitions: usize,
}

pub fn build_causal_graph(trajectories: &[Trajectory]) -> CausalTransitionGraph {
    let mut state_set: BTreeSet<String> = BTreeSet::new();
    let mut transition_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut from_totals: BTreeMap<String, usize> = BTreeMap::new();

    let mut error_transitions = 0usize;
    let mut repair_transitions = 0usize;
    let mut total_transitions = 0usize;

    for traj in trajectories {
        let mut state_seq: Vec<TrajectoryState> = Vec::new();
        state_seq.push(TrajectoryState::Start);

        let mut in_error = false;
        let mut last_error_sig = String::new();

        for step in &traj.steps {
            let is_err = step.result.outcome != StepOutcome::Ok
                || step.result.exit_code.map_or(false, |c| c != 0);

            if is_err {
                let sig = step
                    .result
                    .error_signature
                    .clone()
                    .unwrap_or_else(|| format!("{}:err", step.tool_name));
                last_error_sig = sig.clone();
                state_seq.push(TrajectoryState::Error(sig));
                in_error = true;
                error_transitions += 1;
            } else if in_error {
                // First successful step after an error is a repair step
                state_seq.push(TrajectoryState::Repair(step.tool_name.clone()));
                in_error = false;
                repair_transitions += 1;
            } else {
                state_seq.push(TrajectoryState::Tool(step.tool_name.clone()));
            }
        }

        let terminal_outcome = if in_error {
            format!("fail_{last_error_sig}")
        } else {
            "success".to_string()
        };
        state_seq.push(TrajectoryState::Terminal(terminal_outcome));

        for window in state_seq.windows(2) {
            let from = window[0].label();
            let to = window[1].label();
            state_set.insert(from.clone());
            state_set.insert(to.clone());

            *transition_counts.entry((from.clone(), to)).or_insert(0) += 1;
            *from_totals.entry(from).or_insert(0) += 1;
            total_transitions += 1;
        }
    }

    let k = state_set.len().max(1);
    let alpha = 1.0f64; // Laplace-Dirichlet smoothing prior

    let mut edges = Vec::new();
    for ((from, to), count) in &transition_counts {
        let total_from = from_totals.get(from).copied().unwrap_or(0);
        let numerator = (*count as f64) + alpha;
        let denominator = (total_from as f64) + (k as f64 * alpha);
        let posterior_probability = numerator / denominator;

        edges.push(TransitionEdge {
            from: from.clone(),
            to: to.clone(),
            count: *count,
            posterior_probability,
        });
    }

    let states: Vec<String> = state_set.into_iter().collect();

    CausalTransitionGraph {
        states,
        edges,
        total_transitions,
        error_transitions,
        repair_transitions,
    }
}

pub fn render_mermaid_state_diagram(graph: &CausalTransitionGraph) -> String {
    let mut out = String::from("stateDiagram-v2\n");
    for edge in &graph.edges {
        let from_clean = edge.from.replace(':', "_");
        let to_clean = edge.to.replace(':', "_");
        out.push_str(&format!(
            "    {} --> {}: n={} (p={:.2})\n",
            from_clean, to_clean, edge.count, edge.posterior_probability
        ));
    }
    out
}

pub fn render_dot_graph(graph: &CausalTransitionGraph) -> String {
    let mut out = String::from("digraph CausalTrajectoryGraph {\n    rankdir=LR;\n");
    for edge in &graph.edges {
        let color = if edge.from.starts_with("Error") || edge.to.starts_with("Error") {
            "red"
        } else if edge.from.starts_with("Repair") || edge.to.starts_with("Repair") {
            "blue"
        } else {
            "black"
        };
        out.push_str(&format!(
            "    \"{}\" -> \"{}\" [label=\"n={}, p={:.2}\", color={}];\n",
            edge.from, edge.to, edge.count, edge.posterior_probability, color
        ));
    }
    out.push_str("}\n");
    out
}

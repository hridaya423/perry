//! `TaskPlan.swift`.

use perry_runtimes::execution_plan::ExecutionPlan;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTaskPlan {
    pub goal: String,
    pub thread_id: Uuid,
}

impl AgentTaskPlan {
    pub fn new(goal: impl Into<String>, thread_id: Uuid) -> Self {
        Self { goal: goal.into(), thread_id }
    }
}

#[derive(Debug, Clone)]
pub enum TaskPlan {
    Executable(ExecutionPlan),
    Agent(AgentTaskPlan),
}

impl TaskPlan {
    pub fn goal(&self) -> &str {
        match self {
            Self::Executable(plan) => plan.goal(),
            Self::Agent(plan) => &plan.goal,
        }
    }

    pub fn action_count(&self) -> usize {
        match self {
            Self::Executable(plan) => plan.actions().len(),
            Self::Agent(_) => 0,
        }
    }

    pub fn action_summaries(&self) -> Vec<String> {
        match self {
            Self::Executable(plan) => plan.actions().iter().map(|action| action.summary.clone()).collect(),
            Self::Agent(_) => Vec::new(),
        }
    }

    pub fn action_ids(&self) -> Vec<String> {
        match self {
            Self::Executable(plan) => plan.actions().iter().map(|action| action.id.raw_value().to_owned()).collect(),
            Self::Agent(_) => Vec::new(),
        }
    }
}

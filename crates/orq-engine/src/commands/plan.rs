use orq_core::plan::{Plan, PlanError, PlanValidation, validate_plan};
use serde_json::Value;

use super::CommandError;

pub fn parse(plan: &Value) -> Result<Plan, CommandError> {
    let plan = Plan::from_text(&plan.to_string()).map_err(|error| match error {
        PlanError::MissingTaskId => CommandError::Rejected(error.to_string()),
        PlanError::InvalidFlag(_) | PlanError::InvalidDocument { .. } => {
            CommandError::Invalid(error.to_string())
        }
    })?;
    plan.validate_task_states()
        .map_err(CommandError::Rejected)?;
    Ok(plan)
}

pub fn validate(plan: &Value) -> Result<PlanValidation, CommandError> {
    Ok(validate_plan(&parse(plan)?))
}

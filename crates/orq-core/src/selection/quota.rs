use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Utc};

use crate::config::{Config, Model, Policy, find_model};

use super::evidence::numeric;
use super::{Capacity, QuotaAssessment, QuotaState, SelectionError, number, number_text};

impl Capacity {
    pub fn merge_in_flight<'a>(
        &mut self,
        config: &Config,
        open_assignments: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) {
        let mut providers = BTreeMap::<&str, u64>::new();
        let mut budgets = BTreeMap::<&str, u64>::new();
        for (provider, model) in open_assignments {
            *providers.entry(provider).or_default() += 1;
            if let Ok(model) = find_model(config, provider, model) {
                for budget in &model.budgets {
                    *budgets.entry(budget).or_default() += 1;
                }
            }
        }
        if !providers.is_empty() || self.in_flight_by_budget.is_some() {
            let by_budget = self.in_flight_by_budget.get_or_insert_with(BTreeMap::new);
            for (id, budget) in &config.budgets {
                let manual = self.in_flight.get(&budget.provider).copied().unwrap_or(0);
                let counted = providers
                    .get(budget.provider.as_str())
                    .copied()
                    .unwrap_or(0);
                if manual <= counted {
                    let in_flight = by_budget.entry(id.clone()).or_default();
                    *in_flight = (*in_flight).max(budgets.get(id.as_str()).copied().unwrap_or(0));
                }
            }
        }
        for (provider, count) in providers {
            let in_flight = self.in_flight.entry(provider.to_owned()).or_default();
            *in_flight = (*in_flight).max(count);
        }
    }

    pub(super) fn orchestrator_provider(&self) -> Option<&str> {
        self.orchestrator.as_ref()?.provider.as_deref()
    }
}

pub fn orchestrator_budgets<'a>(config: &'a Config, capacity: &'a Capacity) -> HashSet<&'a str> {
    let Some(orchestrator) = &capacity.orchestrator else {
        return HashSet::new();
    };
    if !orchestrator.budgets.is_empty() {
        return orchestrator.budgets.iter().map(String::as_str).collect();
    }
    orchestrator
        .provider
        .as_deref()
        .zip(orchestrator.model.as_deref())
        .and_then(|(provider, model)| find_model(config, provider, model).ok())
        .into_iter()
        .flat_map(|model| model.budgets.iter().map(String::as_str))
        .collect()
}

pub fn assess_quota(
    config: &Config,
    policy: &Policy,
    model: &Model,
    capacity: &Capacity,
    now: DateTime<Utc>,
) -> Result<QuotaAssessment, SelectionError> {
    let orchestrator_budgets = orchestrator_budgets(config, capacity);
    let mut result = QuotaAssessment::default();
    for id in &model.budgets {
        let budget = config
            .budgets
            .get(id)
            .ok_or_else(|| SelectionError::MissingKey(id.clone()))?;
        let mut reserve = &budget.reserve_pct;
        if orchestrator_budgets.contains(id.as_str())
            && numeric(&policy.orchestrator_reserve_pct) > numeric(reserve)
        {
            reserve = &policy.orchestrator_reserve_pct;
        }
        let observation = capacity.budgets.get(id);
        let remaining = observation.and_then(|observation| observation.remaining_pct.as_ref());
        let state = match remaining.map(numeric) {
            _ if observation.is_some_and(|observation| observation.blocked) => {
                QuotaState::Exhausted
            }
            Some(remaining) if remaining <= 0.0 => QuotaState::Exhausted,
            None => QuotaState::Unknown,
            Some(remaining) => {
                let date = observation.and_then(|observation| observation.observed_at);
                let expired = if let Some(date) = date {
                    let expiry = number(Some(&policy.quota_expiry_minutes), "cuota_caducidad_min")?;
                    (now - date).as_seconds_f64() > expiry * 60.0
                } else {
                    true
                };
                if expired {
                    result
                        .details
                        .push(format!("{id}: lectura obsoleta o sin hora"));
                    QuotaState::Unknown
                } else if remaining <= numeric(reserve) {
                    QuotaState::Reserve
                } else if remaining <= numeric(&budget.pressure_pct) {
                    QuotaState::Pressure
                } else {
                    QuotaState::Normal
                }
            }
        };
        let mut detail = format!("{id}: {}", state.as_str());
        if let Some(remaining) = remaining {
            detail.push_str(&format!(
                " ({} % restante, reserva {} %)",
                number_text(remaining),
                number_text(reserve)
            ));
            if state != QuotaState::Unknown {
                let headroom = numeric(remaining) - numeric(reserve);
                result.headroom = Some(
                    result
                        .headroom
                        .map_or(headroom, |previous| previous.min(headroom)),
                );
            }
        }
        result.details.push(detail);
        result.state = result.state.max(state);
    }
    Ok(result)
}

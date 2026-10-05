//! Bounds the observations one task may have in flight.
use std::{collections::HashMap, sync::Arc};

use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::json;

/// Observations take no admission; this bounds how many distinct requests
/// one task may have in flight instead. Retries of an in-flight request ID
/// share its slot.
#[derive(Default)]
pub(super) struct Observations {
    in_flight: InFlight,
}

type InFlight = Arc<std::sync::Mutex<HashMap<String, HashMap<String, usize>>>>;

pub(super) struct ObservationSlot {
    in_flight: InFlight,
    task_id: String,
    request_id: String,
}

const OBSERVATIONS_IN_FLIGHT: usize = 4;

impl Observations {
    pub(super) fn acquire(
        &self,
        task_id: &str,
        request_id: &str,
    ) -> Result<ObservationSlot, CommandError> {
        let mut in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let requests = in_flight.entry(task_id.to_owned()).or_default();
        if !requests.contains_key(request_id) && requests.len() >= OBSERVATIONS_IN_FLIGHT {
            return Err(CommandError::new(
                ErrorCode::LimitExceeded,
                "the task already has the maximum number of observations in flight",
            )
            .with_details(json!({
                "taskId": task_id,
                "limit": "observation_concurrency",
                "max": OBSERVATIONS_IN_FLIGHT,
            })));
        }
        *requests.entry(request_id.to_owned()).or_default() += 1;
        Ok(ObservationSlot {
            in_flight: self.in_flight.clone(),
            task_id: task_id.to_owned(),
            request_id: request_id.to_owned(),
        })
    }
}

impl Drop for ObservationSlot {
    fn drop(&mut self) {
        let mut in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(requests) = in_flight.get_mut(&self.task_id) else {
            return;
        };
        if let Some(count) = requests.get_mut(&self.request_id) {
            *count -= 1;
            if *count == 0 {
                requests.remove(&self.request_id);
            }
        }
        if requests.is_empty() {
            in_flight.remove(&self.task_id);
        }
    }
}

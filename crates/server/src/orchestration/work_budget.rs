//! Trusted budget operations share the same operator and dispatcher authority as admission.
use super::{
    AuthenticatedOperator, BudgetReservation, OrchestrationService, PilotApiError,
    ReservationRequest, ReservationSettlement,
};
use axum::http::StatusCode;

impl OrchestrationService {
    /// Reserve resources before a launch intent. The principal must come from verified transport.
    /// A returned reservation is accounting evidence; its deadline and launch fence still apply.
    pub async fn reserve_budget(
        &self,
        principal: &AuthenticatedOperator,
        work_id: &str,
        request: &ReservationRequest,
    ) -> Result<BudgetReservation, PilotApiError> {
        self.authorize(Some(principal))?;
        self.require_work_authority()?;
        Ok(self.store.reserve(&principal.id, work_id, request).await?)
    }

    /// Accept trusted no-launch/completion evidence; never exposed as a client refund command.
    /// Unknown usage remains reserved until positive evidence provides known accounting.
    pub async fn settle_budget(
        &self,
        principal: &AuthenticatedOperator,
        work_id: &str,
        reservation_id: &str,
        settlement: ReservationSettlement,
    ) -> Result<BudgetReservation, PilotApiError> {
        self.authorize(Some(principal))?;
        self.require_work_authority()?;
        Ok(self
            .store
            .settle(&principal.id, work_id, reservation_id, settlement)
            .await?)
    }

    pub(super) fn require_work_authority(&self) -> Result<(), PilotApiError> {
        if !self.execution_enabled {
            return Err(PilotApiError::new(
                StatusCode::CONFLICT,
                "pilot_activation_required",
                "Activate a valid exclusive pilot before changing Work.",
            ));
        }
        Ok(())
    }
}

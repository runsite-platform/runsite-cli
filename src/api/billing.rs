use super::{ApiClient, Balance, Invoice, InvoiceList, SpendingLimit, SpendingLimitUpdate, Usage};
use crate::error::ApiError;
use anyhow::{anyhow, Result};

const LIMIT_ROUTE: &str = "/api/v1/billing/spending-limit";

/// A server released before billing answers a bare "Not Found" for the whole route.
fn explain_missing_route(error: anyhow::Error) -> anyhow::Error {
    match error.downcast_ref::<ApiError>() {
        Some(ApiError::NotFound { message }) if message == "Not Found" => {
            anyhow!("This Runsite server does not support billing commands yet")
        }
        _ => error,
    }
}

impl ApiClient {
    pub async fn balance(&self) -> Result<Balance> {
        self.get("/api/v1/billing/balance")
            .await
            .map_err(explain_missing_route)
    }

    pub async fn usage(&self) -> Result<Usage> {
        self.get("/api/v1/billing/usage")
            .await
            .map_err(explain_missing_route)
    }

    pub async fn invoices(&self, limit: u8) -> Result<Vec<Invoice>> {
        let list: InvoiceList = self
            .get_with_query("/api/v1/billing/invoices", &[("limit", limit.to_string())])
            .await
            .map_err(explain_missing_route)?;
        Ok(list.invoices)
    }

    pub async fn statement_pdf(&self, month: &str) -> Result<Vec<u8>> {
        self.get_bytes(&format!("/api/v1/billing/invoices/{month}/pdf"))
            .await
            .map_err(explain_missing_route)
    }

    pub async fn spending_limit(&self) -> Result<SpendingLimit> {
        self.get(LIMIT_ROUTE).await.map_err(explain_missing_route)
    }

    pub async fn update_spending_limit(&self, body: &SpendingLimitUpdate) -> Result<SpendingLimit> {
        self.put(LIMIT_ROUTE, body)
            .await
            .map_err(explain_missing_route)
    }
}

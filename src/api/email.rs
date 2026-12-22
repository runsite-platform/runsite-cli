use super::{ApiClient, EmailDomain, EmailDomainList, EmailService, EmailServiceList, EmailStats};
use anyhow::Result;
use uuid::Uuid;

impl ApiClient {
    /// Every email service of the workspace; they are not scoped to a project.
    pub async fn email_services(&self) -> Result<Vec<EmailService>> {
        let list: EmailServiceList = self.get("/api/v1/email/services").await?;
        Ok(list.email_services)
    }

    /// An email service ID, read on its own, or a name looked up in the workspace.
    pub async fn resolve_email_service(&self, name_or_id: &str) -> Result<EmailService> {
        if let Ok(id) = Uuid::parse_str(name_or_id) {
            return self.get(&email_service_path(id)).await;
        }
        let services = self.email_services().await?;
        self.find(services, Some(name_or_id)).await
    }

    pub async fn email_domains(&self, email_service_id: Uuid) -> Result<Vec<EmailDomain>> {
        let list: EmailDomainList = self
            .get(&format!("{}/domains", email_service_path(email_service_id)))
            .await?;
        Ok(list.domains)
    }

    pub async fn verify_email_domain(
        &self,
        email_service_id: Uuid,
        domain_id: Uuid,
    ) -> Result<EmailDomain> {
        self.post_empty(&format!(
            "{}/domains/{domain_id}/verify",
            email_service_path(email_service_id)
        ))
        .await
    }

    pub async fn email_stats(&self, email_service_id: Uuid) -> Result<EmailStats> {
        self.get(&format!("{}/stats", email_service_path(email_service_id)))
            .await
    }
}

fn email_service_path(email_service_id: Uuid) -> String {
    format!("/api/v1/email/services/{email_service_id}")
}

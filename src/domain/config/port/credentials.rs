//! Explicit, volatile credentials for an externally owned HTTP session.
//! Transport lifecycle code cannot replace this owner's credentials.

use std::sync::Arc;

use crate::error::{CoreSdkError, ErrorCode, Result};

/// The producer's opaque session generation, not an identity inferred from a JWT.
#[derive(Clone, PartialEq, Eq)]
pub struct ServiceCredentialOwner {
    pub tenant_id: String,
    pub user_id: String,
    pub generation: u64,
}

/// One coherent credential/principal snapshot. Deliberately not Debug or Serialize.
#[derive(Clone)]
pub struct ServiceCredentials {
    pub owner: ServiceCredentialOwner,
    pub bearer: String,
    pub session_id: String,
}

/// Reads local authority only: no network, token renewal, persistence or logging.
#[async_trait::async_trait]
pub trait ServiceCredentialSource: Send + Sync {
    async fn current(&self) -> Option<ServiceCredentials>;
}

/// A request stays with this owner through redirects/retries/renewal.
/// The source may replace a token within the same session; another owner cannot
/// be adopted by an already-started request.
#[derive(Clone)]
pub struct ServiceCredentialLease {
    source: Arc<dyn ServiceCredentialSource>,
    owner: ServiceCredentialOwner,
    attempt: Option<ServiceCredentials>,
}

impl ServiceCredentialLease {
    pub fn owner(&self) -> &ServiceCredentialOwner {
        &self.owner
    }

    pub async fn capture(source: Arc<dyn ServiceCredentialSource>) -> Result<Self> {
        let credentials = source.current().await.ok_or_else(scope_changed)?;
        validate(&credentials)?;
        Ok(Self {
            source,
            owner: credentials.owner,
            attempt: None,
        })
    }

    pub async fn credentials(&self) -> Result<ServiceCredentials> {
        let credentials = self.source.current().await.ok_or_else(scope_changed)?;
        validate(&credentials)?;
        if credentials.owner != self.owner {
            return Err(scope_changed());
        }
        Ok(self.attempt.clone().unwrap_or(credentials))
    }

    /// Freeze the bearer sent by one attempt. Use the original lease for a later retry.
    /// Both handles still reject a snapshot from another owner.
    pub async fn for_attempt(&self) -> Result<Self> {
        Ok(Self {
            attempt: Some(self.credentials().await?),
            ..self.clone()
        })
    }

    pub async fn ensure_current(&self) -> Result<()> {
        self.credentials().await.map(|_| ())
    }
}

fn validate(credentials: &ServiceCredentials) -> Result<()> {
    if credentials.owner.tenant_id.trim().is_empty()
        || credentials.owner.user_id.trim().is_empty()
        || credentials.bearer.trim().is_empty()
    {
        return Err(scope_changed());
    }
    Ok(())
}

fn scope_changed() -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::NotConnected,
        "HTTP request cancelled: credential owner changed",
    )
}

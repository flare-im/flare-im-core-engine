//! Explicit, volatile credentials for an externally owned HTTP session.
//! Transport lifecycle code cannot replace this owner's credentials.

use std::sync::Arc;

use crate::error::{CoreSdkError, ErrorCode, Result};

/// The producer's opaque session generation, not an identity inferred from a JWT.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpCredentialOwner {
    pub tenant_id: String,
    pub user_id: String,
    pub generation: u64,
}

/// One coherent credential/principal snapshot. Deliberately not Debug or Serialize.
#[derive(Clone)]
pub struct HttpCredentials {
    pub owner: HttpCredentialOwner,
    pub bearer: String,
    pub session_id: String,
}

/// Reads local authority only: no network, token renewal, persistence or logging.
#[async_trait::async_trait]
pub trait HttpCredentialSource: Send + Sync {
    async fn current(&self) -> Option<HttpCredentials>;
}

/// A request stays with this owner through redirects/retries/renewal.
/// The source may replace a token within the same session; another owner cannot
/// be adopted by an already-started request.
#[derive(Clone)]
pub struct HttpCredentialLease {
    source: Arc<dyn HttpCredentialSource>,
    owner: HttpCredentialOwner,
}

impl HttpCredentialLease {
    pub fn owner(&self) -> &HttpCredentialOwner {
        &self.owner
    }

    pub async fn capture(source: Arc<dyn HttpCredentialSource>) -> Result<Self> {
        let credentials = source.current().await.ok_or_else(scope_changed)?;
        validate(&credentials)?;
        Ok(Self {
            source,
            owner: credentials.owner,
        })
    }

    pub async fn credentials(&self) -> Result<HttpCredentials> {
        let credentials = self.source.current().await.ok_or_else(scope_changed)?;
        validate(&credentials)?;
        if credentials.owner != self.owner {
            return Err(scope_changed());
        }
        Ok(credentials)
    }

    pub async fn ensure_current(&self) -> Result<()> {
        self.credentials().await.map(|_| ())
    }
}

fn validate(credentials: &HttpCredentials) -> Result<()> {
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

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/credential_scope/tests.rs"]
mod tests;

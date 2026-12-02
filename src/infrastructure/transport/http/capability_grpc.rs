//! Native capability service transport. The session owner supplies the caller and epoch.

use std::sync::Arc;

use flare_grpc_proto::capability::{
    ListCapabilitiesRequest, capability_service_client::CapabilityServiceClient,
};
use tokio::sync::Mutex;
use tonic::metadata::MetadataValue;
use tonic::transport::{Channel, Endpoint};

use super::HttpRequestContext;
use crate::error::{CoreSdkError, Result};
use crate::infrastructure::protocol::wire::capability::{
    CapabilityCall, CapabilityDescriptorDto, CapabilityReply,
};

pub(crate) struct CapabilityGrpc {
    endpoint: String,
    channel: Mutex<Option<Channel>>,
    request_context: Arc<HttpRequestContext>,
}

impl CapabilityGrpc {
    pub(crate) fn new(endpoint: String, request_context: Arc<HttpRequestContext>) -> Self {
        Self {
            endpoint,
            channel: Mutex::new(None),
            request_context,
        }
    }

    pub(crate) async fn epoch(&self) -> u64 {
        self.request_context.core_epoch().await
    }

    async fn connect(&self) -> Result<CapabilityServiceClient<Channel>> {
        let mut cached = self.channel.lock().await;
        if let Some(channel) = cached.as_ref() {
            return Ok(CapabilityServiceClient::new(channel.clone()));
        }
        let channel = Endpoint::from_shared(self.endpoint.clone())
            .map_err(|e| CoreSdkError::system(format!("capability endpoint: {e}")))?
            .connect()
            .await
            .map_err(|e| CoreSdkError::system(format!("capability connect: {e}")))?;
        *cached = Some(channel.clone());
        Ok(CapabilityServiceClient::new(channel))
    }

    async fn enrich_metadata<T>(
        &self,
        request: &mut tonic::Request<T>,
        epoch: u64,
        user: &str,
        tenant: &str,
    ) -> Result<()> {
        self.request_context.ensure_core_epoch(epoch).await?;
        let metadata = request.metadata_mut();
        for (name, value) in [("x-user-id", user.trim()), ("x-tenant-id", tenant)] {
            if !value.is_empty() {
                let value = MetadataValue::try_from(value).map_err(|_| {
                    CoreSdkError::system(format!("invalid capability metadata: {name}"))
                })?;
                metadata.insert(name, value);
            }
        }
        let trace = uuid::Uuid::new_v4().to_string();
        if let Ok(trace) = MetadataValue::try_from(trace.as_str()) {
            metadata.insert("x-trace-id", trace);
        }
        for (name, value) in self.request_context.build_core_headers().await {
            if name.eq_ignore_ascii_case("authorization") {
                let value = MetadataValue::try_from(value.as_str()).map_err(|_| {
                    CoreSdkError::system("invalid capability authorization metadata")
                })?;
                metadata.insert("authorization", value);
            }
        }
        self.request_context.ensure_core_epoch(epoch).await
    }

    pub(crate) async fn dispatch(
        &self,
        epoch: u64,
        call: CapabilityCall,
    ) -> Result<CapabilityReply> {
        let mut client = self.connect().await?;
        let mut request: tonic::Request<flare_grpc_proto::capability::DispatchCapabilityRequest> =
            tonic::Request::new(call.try_into()?);
        let user = request.get_ref().user_id.clone();
        let tenant = request.get_ref().tenant_id.clone();
        self.enrich_metadata(&mut request, epoch, &user, &tenant)
            .await?;
        let response = client.dispatch(request).await;
        self.request_context.ensure_core_epoch(epoch).await?;
        response
            .map_err(|status| CoreSdkError::system(format!("Dispatch: {}", status.code())))?
            .into_inner()
            .try_into()
    }

    pub(crate) async fn list(
        &self,
        epoch: u64,
        user: Option<String>,
        tenant: &str,
    ) -> Result<Vec<CapabilityDescriptorDto>> {
        let mut client = self.connect().await?;
        let mut request = tonic::Request::new(ListCapabilitiesRequest {});
        self.enrich_metadata(
            &mut request,
            epoch,
            user.as_deref().unwrap_or_default(),
            tenant,
        )
        .await?;
        let response = client.list_capabilities(request).await;
        self.request_context.ensure_core_epoch(epoch).await?;
        Ok(response
            .map_err(|status| CoreSdkError::system(format!("ListCapabilities: {}", status.code())))?
            .into_inner()
            .capabilities
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/infrastructure/transport/http/capability_grpc/tests.rs"]
mod tests;

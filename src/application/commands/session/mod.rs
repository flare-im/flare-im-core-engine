use std::{future::Future, sync::Arc};

use crate::domain::session::port::SessionGeneration;
use crate::error::Result;

#[derive(Clone, Default)]
pub(crate) struct SessionOperation(Option<Arc<dyn SessionGeneration>>);

impl SessionOperation {
    pub(crate) fn new(generation: Arc<dyn SessionGeneration>) -> Self {
        Self(Some(generation))
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn generation_guard(&self) -> Option<&dyn SessionGeneration> {
        self.0.as_deref()
    }

    pub(crate) fn retired(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|generation| !generation.is_current())
    }

    pub(crate) async fn capture_user(&self) -> Result<Option<String>> {
        match &self.0 {
            Some(generation) => generation.capture_user().await,
            None => Ok(None),
        }
    }

    pub(crate) async fn ensure_active(&self) -> Result<()> {
        self.capture_user().await.map(|_| ())
    }

    pub(crate) fn guard_callback<T: 'static>(
        &self,
        callback: Option<Arc<dyn Fn(T) + Send + Sync>>,
    ) -> Option<Arc<dyn Fn(T) + Send + Sync>> {
        let session = self.clone();
        callback.map(|callback| {
            Arc::new(move |value| {
                if !session.retired() {
                    callback(value);
                }
            }) as _
        })
    }

    pub(crate) async fn run<T>(&self, operation: impl Future<Output = Result<T>>) -> Result<T> {
        self.run_with_user(|_| operation).await
    }

    pub(crate) async fn run_with_user<T, F, Fut>(&self, operation: F) -> Result<T>
    where
        F: FnOnce(Option<String>) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        match &self.0 {
            Some(generation) => run_with_user(generation.as_ref(), operation).await,
            None => operation(None).await,
        }
    }
}

pub(crate) async fn run_with_user<T, F, Fut>(
    generation: &dyn SessionGeneration,
    operation: F,
) -> Result<T>
where
    F: FnOnce(Option<String>) -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let user_id = generation.capture_user().await?;
    let operation = operation(user_id.clone());
    tokio::select! {
        biased;
        _ = generation.wait_until_session_changes(user_id.as_deref().unwrap_or_default()) => Err(generation.session_changed_error()),
        result = operation => {
            generation.ensure_unchanged(user_id.as_deref()).await?;
            result
        }
    }
}

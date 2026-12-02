use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::domain::config::port::ServiceCredentialLease;
use crate::domain::session::port::TaskSpawner;
use crate::domain::{FileDownloadProgress, FileDownloadProgressCallback};
use crate::error::{CoreSdkError, ErrorCode, Result};

use super::http_client::send_failure;
use super::service_transfer::cancelled;

pub(super) async fn receive(
    tasks: &dyn TaskSpawner,
    response: reqwest::Response,
    destination: PathBuf,
    progress: Option<FileDownloadProgressCallback>,
    lease: Option<ServiceCredentialLease>,
) -> Result<()> {
    let cancellation = CancellationToken::new();
    let _cancel_on_drop = cancellation.clone().drop_guard();
    let (complete, result) = oneshot::channel();
    tasks.detach(Box::pin(async move {
        let result = download(response, &destination, progress, lease, &cancellation).await;
        // A cancelled caller can leave while the transfer is removing its staged file.
        let _ = complete.send(result);
    }));
    result.await.map_err(|_| {
        CoreSdkError::localized(ErrorCode::InternalError, "HTTP download worker stopped")
    })?
}

fn file_error(error: std::io::Error) -> CoreSdkError {
    CoreSdkError::localized(
        ErrorCode::OperationFailed,
        format!("download write failed: {error}"),
    )
}

async fn download(
    response: reqwest::Response,
    destination: &Path,
    progress: Option<FileDownloadProgressCallback>,
    lease: Option<ServiceCredentialLease>,
    cancellation: &CancellationToken,
) -> Result<()> {
    if cancellation.is_cancelled() {
        return Err(cancelled());
    }
    let staged =
        destination.with_file_name(format!(".{}.flaredownload", uuid::Uuid::new_v4().simple()));
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&staged)
        .await
        .map_err(file_error)?;
    let streamed = stream_file(response, &mut file, progress, cancellation).await;
    drop(file);
    let result = async {
        streamed?;
        if let Some(lease) = lease {
            lease.ensure_current().await?;
        }
        if cancellation.is_cancelled() {
            return Err(cancelled());
        }
        tokio::fs::rename(&staged, destination)
            .await
            .map_err(file_error)
    }
    .await;
    if result.is_err()
        && let Err(error) = tokio::fs::remove_file(&staged).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        tracing::debug!(%error, "removing an incomplete HTTP download failed");
    }
    result
}

async fn stream_file(
    response: reqwest::Response,
    file: &mut tokio::fs::File,
    progress: Option<FileDownloadProgressCallback>,
    cancellation: &CancellationToken,
) -> Result<()> {
    let total = response.content_length();
    let mut stream = response.bytes_stream();
    let mut downloaded = 0_u64;
    while let Some(chunk) = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(cancelled()),
        chunk = stream.next() => chunk,
    } {
        let chunk = chunk.map_err(send_failure)?;
        file.write_all(&chunk).await.map_err(file_error)?;
        downloaded = downloaded.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if let Some(report) = &progress {
            report(FileDownloadProgress { downloaded, total });
        }
    }
    file.flush().await.map_err(file_error)
}

#[derive(Debug, Clone)]
pub struct MediaAccessUrl {
    pub url: String,
    pub cdn_url: Option<String>,
}

/// 媒体访问结果。优先返回本地缓存路径，缓存未命中时返回短时远程地址。
#[derive(Debug, Clone)]
pub struct MediaResolvedAccess {
    /// `"local"` 或 `"remote"`
    pub source: String,
    pub local_path: Option<String>,
    pub remote: Option<MediaAccessUrl>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaDestinationKind {
    InlineDisplay,
    SaveToDevice,
    Path,
    Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaDestinationDescriptor {
    pub kind: MediaDestinationKind,
    pub path: Option<String>,
}

impl MediaDestinationDescriptor {
    pub fn inline_display() -> Self {
        Self {
            kind: MediaDestinationKind::InlineDisplay,
            path: None,
        }
    }

    pub fn save_to_device() -> Self {
        Self {
            kind: MediaDestinationKind::SaveToDevice,
            path: None,
        }
    }

    pub fn path(path: impl Into<String>) -> Self {
        Self {
            kind: MediaDestinationKind::Path,
            path: Some(path.into()),
        }
    }

    pub fn bytes() -> Self {
        Self {
            kind: MediaDestinationKind::Bytes,
            path: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderableMediaKind {
    LocalPath,
    RemoteUrl,
    ObjectUrl,
    Bytes,
}

#[derive(Debug, Clone)]
pub struct RenderableMedia {
    pub file_id: String,
    pub destination: MediaDestinationDescriptor,
    pub kind: RenderableMediaKind,
    pub render_url: Option<String>,
    pub local_path: Option<String>,
    pub remote: Option<MediaAccessUrl>,
}

impl RenderableMedia {
    pub fn from_resolved_access(file_id: impl Into<String>, resolved: MediaResolvedAccess) -> Self {
        if let Some(local_path) = resolved.local_path.filter(|path| !path.trim().is_empty()) {
            return Self {
                file_id: file_id.into(),
                destination: MediaDestinationDescriptor::inline_display(),
                kind: RenderableMediaKind::LocalPath,
                render_url: Some(local_path.clone()),
                local_path: Some(local_path),
                remote: None,
            };
        }

        let render_url = resolved.remote.as_ref().map(preferred_media_access_url);
        Self {
            file_id: file_id.into(),
            destination: MediaDestinationDescriptor::inline_display(),
            kind: RenderableMediaKind::RemoteUrl,
            render_url,
            local_path: None,
            remote: resolved.remote,
        }
    }
}

fn preferred_media_access_url(access: &MediaAccessUrl) -> String {
    access
        .cdn_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| access.url.trim())
        .to_string()
}

#[derive(Debug, Clone)]
pub struct UploadedMedia {
    pub file_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size: i64,
    pub url: Option<String>,
    pub cdn_url: Option<String>,
}

/// Resume guarantees for an upload when the caller supplies the same source again.
#[derive(Clone, Copy, Debug, Default)]
pub struct MediaUploadRecovery {
    /// Retrying with the same `transfer_id` in this process sends only missing parts.
    pub same_session: bool,
    /// The upload survives an app restart without the caller supplying the source again.
    pub after_restart: bool,
    /// After a restart the user must pick or re-authorize the file before resuming
    /// (browser File handles and revoked document permissions).
    pub requires_source_reselection: bool,
}

/// A stored attachment can be resolved with just its file ID and message coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaRef {
    pub file_id: String,
    pub conversation_id: String,
    /// The message's `conversation_seq`.
    pub message_seq: u64,
}

/// Resolve an attachment to a short-lived access URL. `expires_in` defaults to one hour.
#[derive(Clone, Debug)]
pub struct ResolveAttachmentRequest {
    pub media: MediaRef,
    pub expires_in: Option<i32>,
}

/// Explicit publication intent. Only validated avatar images become public.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UploadPurpose {
    #[default]
    General,
    Avatar,
    Image,
}
impl UploadPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Avatar => "avatar",
            Self::Image => "image",
        }
    }
}
impl std::str::FromStr for UploadPurpose {
    type Err = ();
    fn from_str(raw: &str) -> std::result::Result<Self, Self::Err> {
        match raw {
            "general" => Ok(Self::General),
            "avatar" => Ok(Self::Avatar),
            "image" => Ok(Self::Image),
            _ => Err(()),
        }
    }
}
#[derive(Debug, Clone)]
pub struct UploadOptions {
    /// Optional host-assigned handle for cancelling an active upload on this login.
    pub transfer_id: Option<String>,
    pub chunk_size: usize,
    pub purpose: UploadPurpose,
}

impl Default for UploadOptions {
    fn default() -> Self {
        Self {
            transfer_id: None,
            chunk_size: 256 * 1024,
            purpose: UploadPurpose::General,
        }
    }
}

/// The cache key of a stable public file address, or `None` when `url` is not one: an http(s)
/// URL on the origin (scheme, host, port) of the deployment's media base, with no credentials,
/// query or fragment. A signed or foreign address never becomes a key, so the cache is not a
/// general URL fetcher. The key is the address as given, so a row's URL finds its copy.
pub fn public_media_cache_key(url: &str, media_base: &str) -> Option<String> {
    use flare_im_core_protocol::access::ParsedUrl;
    let url = url.trim();
    // `ParsedUrl` refuses credentials and gives no port when it is the scheme's default.
    let parsed = ParsedUrl::parse(url).ok()?;
    let base = ParsedUrl::parse(media_base.trim()).ok()?;
    let plain = matches!(parsed.scheme(), "https" | "http")
        && parsed.query().is_none()
        && parsed.fragment().is_none()
        && parsed.path().len() > 1;
    let same_origin = parsed.scheme() == base.scheme()
        && parsed.host_str() == base.host_str()
        && parsed.port() == base.port();
    (plain && same_origin).then(|| url.to_owned())
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/media/model/access/tests.rs"]
mod tests;

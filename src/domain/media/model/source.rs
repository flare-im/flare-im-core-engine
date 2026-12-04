use crate::domain::media::port::UploadInput;

/// Where the media of an outgoing message comes from.
///
/// `MessageBuildApi::create_image`, `create_video`, `create_audio`, `create_file` and
/// `create_image_group` take one per media item. An [`MediaSource::Uploaded`] id goes out as it is;
/// every other variant is a local source that `send` uploads before the message leaves, then
/// replaces with the uploaded id. Which variant a string belongs to is the caller's statement:
/// Core never guesses from the text, so an uploaded id that looks like a path is never uploaded.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MediaSource {
    /// A file already on the media service, by the id its upload returned. Never uploaded.
    Uploaded {
        /// The media service file id.
        id: String,
    },
    /// A local file path: Unix (`/tmp/a.png`, `./a.png`), Windows (`C:\a.png`, `C:/a.png`) or
    /// UNC (`\\server\share\a.png`).
    Path(String),
    /// A platform URI: `file://`, Android `content://`, iOS `ph://` / `assets-library://`, and
    /// cross-platform temp URIs (`rnfs://`, `wxfile://`, `uni://`, `asset://`).
    Uri(String),
    /// A browser `blob:` URL, or a `data:` URL (`data:<mime>;name=<encoded name>;size=<bytes>;base64,…`).
    Blob(String),
}

impl MediaSource {
    /// The id, path, URI or URL this source names.
    pub fn locator(&self) -> &str {
        match self {
            Self::Uploaded { id } => id,
            Self::Path(locator) | Self::Uri(locator) | Self::Blob(locator) => locator,
        }
    }

    /// Whether `send` uploads this source: every variant except [`MediaSource::Uploaded`].
    pub fn is_local(&self) -> bool {
        !matches!(self, Self::Uploaded { .. })
    }

    /// What the uploader reads for a local source; `None` for an uploaded one.
    pub(crate) fn upload_source(&self) -> Option<UploadInput> {
        match self {
            Self::Uploaded { .. } => None,
            Self::Path(path) => Some(UploadInput::path(path.trim())),
            Self::Uri(uri) => {
                let uri = uri.trim();
                Some(match uri.strip_prefix("file://") {
                    Some(rest) => UploadInput::path(file_url_path(rest)),
                    None if ["ph://", "assets-library://", "asset://", "assets://"]
                        .iter()
                        .any(|scheme| uri.starts_with(scheme)) =>
                    {
                        UploadInput::asset(uri)
                    }
                    None => UploadInput::uri(uri),
                })
            }
            Self::Blob(url) if url.trim().starts_with("data:") => {
                Some(UploadInput::bytes(url.trim(), Default::default()))
            }
            Self::Blob(url) => Some(UploadInput::blob(url.trim())),
        }
    }
}

/// The path after `file://`: `/Users/…` stays; `/C:/…` drops its leading `/`.
fn file_url_path(after_scheme: &str) -> &str {
    let bytes = after_scheme.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        &after_scheme[1..]
    } else {
        after_scheme
    }
}

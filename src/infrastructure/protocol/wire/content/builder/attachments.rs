use super::{ContentBuilder, DEFAULT_STICKER_DISPLAY_SIDE};
use flare_im_core_protocol_grpc_types::common::{
    AudioContent, AudioInfo, CardContent, EmojiContent, FileContent, ImageContent, ImageFormat,
    ImageGroupContent, ImageInfo, LocationContent, MessageContent, MessageType, StickerContent,
    VideoContent, VideoInfo,
};

impl ContentBuilder {
    /// 原图稳定 id（本地路径或已上传 file_id），写入 `source.image_id` / `source.uuid`。
    pub fn image(primary_media_id: impl Into<String>) -> Self {
        let id = primary_media_id.into();
        let source = ImageInfo {
            uuid: id.clone(),
            image_id: id,
            url: String::new(),
            mime_type: String::new(),
            size: 0,
            width: 0,
            height: 0,
            format: ImageFormat::Unspecified as i32,
            animated: false,
            blurhash: String::new(),
        };
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                    ImageContent {
                        source: Some(source),
                        thumbnail: None,
                        description: String::new(),
                        duration_ms: None,
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Image,
            content: Some(content),
        }
    }

    /// 原图 + 缩略图各自稳定 id（可指向不同本地路径，发送时分别上传）。
    pub fn image_with_thumbnail(
        source_media_id: impl Into<String>,
        thumbnail_media_id: impl Into<String>,
    ) -> Self {
        let sid = source_media_id.into();
        let tid = thumbnail_media_id.into();
        let source = ImageInfo {
            uuid: sid.clone(),
            image_id: sid,
            url: String::new(),
            mime_type: String::new(),
            size: 0,
            width: 0,
            height: 0,
            format: ImageFormat::Unspecified as i32,
            animated: false,
            blurhash: String::new(),
        };
        let thumbnail = ImageInfo {
            uuid: tid.clone(),
            image_id: tid,
            url: String::new(),
            mime_type: String::new(),
            size: 0,
            width: 0,
            height: 0,
            format: ImageFormat::Unspecified as i32,
            animated: false,
            blurhash: String::new(),
        };
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                    ImageContent {
                        source: Some(source),
                        thumbnail: Some(thumbnail),
                        description: String::new(),
                        duration_ms: None,
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Image,
            content: Some(content),
        }
    }

    pub fn source(mut self, info: ImageInfo) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                ref mut i,
            )) = c.content
        {
            i.source = Some(info);
        }
        self
    }

    pub fn image_thumbnail(mut self, info: ImageInfo) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                ref mut i,
            )) = c.content
        {
            i.thumbnail = Some(info);
        }
        self
    }

    pub fn video_source(mut self, info: VideoInfo) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Video(
                ref mut v,
            )) = c.content
        {
            v.source = Some(info);
        }
        self
    }

    pub fn audio_source(mut self, info: AudioInfo) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Audio(
                ref mut a,
            )) = c.content
        {
            a.source = Some(info);
        }
        self
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content {
            match c.content {
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                        ref mut i,
                    ),
                ) => {
                    i.description = d.into();
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Video(
                        ref mut v,
                    ),
                ) => {
                    v.description = d.into();
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Audio(
                        ref mut a,
                    ),
                ) => {
                    a.description = d.into();
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::LinkCard(
                        ref mut l,
                    ),
                ) => {
                    l.description = d.into();
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Custom(
                        ref mut cu,
                    ),
                ) => {
                    cu.description = d.into();
                }
                _ => {}
            }
        }
        self
    }

    pub fn video(video_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Video(
                    VideoContent {
                        video_id: video_id.into(),
                        source: None,
                        cover: None,
                        description: String::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Video,
            content: Some(content),
        }
    }

    pub fn audio(audio_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Audio(
                    AudioContent {
                        audio_id: audio_id.into(),
                        source: None,
                        description: String::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Audio,
            content: Some(content),
        }
    }

    pub fn file(file_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::File(
                    FileContent {
                        file_id: file_id.into(),
                        file_name: String::new(),
                        mime_type: String::new(),
                        file_size: 0,
                        url: String::new(),
                        description: String::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::File,
            content: Some(content),
        }
    }

    pub fn file_name(mut self, n: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::File(
                ref mut f,
            )) = c.content
        {
            f.file_name = n.into();
        }
        self
    }

    pub fn mime_type(mut self, m: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::File(
                ref mut f,
            )) = c.content
        {
            f.mime_type = m.into();
        }
        self
    }

    pub fn file_size(mut self, s: i64) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::File(
                ref mut f,
            )) = c.content
        {
            f.file_size = s;
        }
        self
    }

    pub fn url(mut self, u: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content {
            match c.content {
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::File(
                        ref mut f,
                    ),
                ) => {
                    f.url = u.into();
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Sticker(
                        ref mut s,
                    ),
                ) => {
                    s.url = u.into();
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                        ref mut img,
                    ),
                ) => {
                    if let Some(ref mut s) = img.source {
                        s.url = u.into();
                    }
                }
                _ => {}
            }
        }
        self
    }

    pub fn location(latitude: f64, longitude: f64) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Location(
                    LocationContent {
                        longitude,
                        latitude,
                        address: String::new(),
                        title: String::new(),
                        zoom: None,
                        snapshot_url: None,
                        snapshot_local_path: None,
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Location,
            content: Some(content),
        }
    }

    pub fn address(mut self, a: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Location(
                    ref mut l,
                ),
            ) = c.content
        {
            l.address = a.into();
        }
        self
    }

    pub fn location_zoom(mut self, zoom: Option<u8>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Location(
                    ref mut l,
                ),
            ) = c.content
        {
            l.zoom = zoom.map(i32::from);
        }
        self
    }

    pub fn location_snapshot_url(mut self, url: Option<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Location(
                    ref mut l,
                ),
            ) = c.content
        {
            l.snapshot_url = url;
        }
        self
    }

    pub fn location_snapshot_local_path(mut self, path: Option<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Location(
                    ref mut l,
                ),
            ) = c.content
        {
            l.snapshot_local_path = path;
        }
        self
    }

    pub fn card(id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Card(
                    CardContent {
                        id: id.into(),
                        title: String::new(),
                        avatar: String::new(),
                        subtitle: String::new(),
                        attributes: std::collections::HashMap::new(),
                        card_type: String::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Card,
            content: Some(content),
        }
    }

    pub fn card_type(mut self, t: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Card(
                ref mut card,
            )) = c.content
        {
            card.card_type = t.into();
        }
        self
    }

    /// 合并 `CardContent.attributes`（名片 elem 的 `extra`，跳过空 key）。
    pub fn card_extend_attributes(
        mut self,
        entries: std::collections::HashMap<String, String>,
    ) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Card(
                ref mut card,
            )) = c.content
        {
            for (k, v) in entries {
                let k = k.trim().to_string();
                if !k.is_empty() {
                    card.attributes.insert(k, v);
                }
            }
        }
        self
    }

    pub fn subtitle(mut self, s: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Card(
                ref mut card,
            )) = c.content
        {
            card.subtitle = s.into();
        }
        self
    }

    pub fn avatar(mut self, u: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Card(
                ref mut card,
            )) = c.content
        {
            card.avatar = u.into();
        }
        self
    }

    pub fn sticker(sticker_id: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Sticker(
                    StickerContent {
                        sticker_id: sticker_id.into(),
                        url: String::new(),
                        width: DEFAULT_STICKER_DISPLAY_SIDE,
                        height: DEFAULT_STICKER_DISPLAY_SIDE,
                        attributes: std::collections::HashMap::new(),
                        package_id: String::new(),
                        format: String::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Sticker,
            content: Some(content),
        }
    }

    pub fn size(mut self, w: i32, h: i32) -> Self {
        if let Some(ref mut c) = self.content {
            match c.content {
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Sticker(
                        ref mut s,
                    ),
                ) => {
                    s.width = w;
                    s.height = h;
                }
                Some(
                    flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                        ref mut img,
                    ),
                ) => {
                    if let Some(ref mut s) = img.source {
                        s.width = w;
                        s.height = h;
                    }
                }
                _ => {}
            }
        }
        self
    }

    pub fn package_id(mut self, p: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Sticker(
                    ref mut s,
                ),
            ) = c.content
        {
            s.package_id = p.into();
        }
        self
    }

    /// 贴纸资源格式（如 `webp`、`png`），写入 proto `format`
    pub fn sticker_format(mut self, f: impl Into<String>) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Sticker(
                    ref mut s,
                ),
            ) = c.content
        {
            s.format = f.into();
        }
        self
    }

    pub fn emoji(emoji: impl Into<String>) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Emoji(
                    EmojiContent {
                        emoji: emoji.into(),
                        description: String::new(),
                        attributes: std::collections::HashMap::new(),
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Emoji,
            content: Some(content),
        }
    }

    /// 本地/资源库动图 id，落库为 **IMAGE** + `ImageContent`（GIF + animated，无缩略图）。
    pub fn gif(gif_id: impl Into<String>) -> Self {
        let id = gif_id.into();
        let source = ImageInfo {
            uuid: id.clone(),
            image_id: id,
            url: String::new(),
            mime_type: "image/gif".into(),
            size: 0,
            width: 0,
            height: 0,
            format: ImageFormat::Gif as i32,
            animated: true,
            blurhash: String::new(),
        };
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                    ImageContent {
                        source: Some(source),
                        thumbnail: None,
                        description: String::new(),
                        duration_ms: None,
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::Image,
            content: Some(content),
        }
    }

    /// 动图时长（毫秒），写入 `ImageContent.duration_ms`
    pub fn image_duration_ms(mut self, ms: i64) -> Self {
        if let Some(ref mut c) = self.content
            && let Some(flare_im_core_protocol_grpc_types::common::message_content::Content::Image(
                ref mut i,
            )) = c.content
        {
            i.duration_ms = Some(ms);
        }
        self
    }

    pub fn image_group(images: Vec<ImageInfo>) -> Self {
        Self::image_group_with_details(images, String::new(), std::collections::HashMap::new())
    }

    pub fn image_group_with_details(
        images: Vec<ImageInfo>,
        description: impl Into<String>,
        metadata: std::collections::HashMap<String, String>,
    ) -> Self {
        let content = MessageContent {
            content: Some(
                flare_im_core_protocol_grpc_types::common::message_content::Content::ImageGroup(
                    ImageGroupContent {
                        images,
                        description: description.into(),
                        attributes: metadata,
                    },
                ),
            ),
        };
        Self {
            message_type: MessageType::ImageGroup,
            content: Some(content),
        }
    }
}

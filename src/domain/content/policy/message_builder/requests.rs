//! 构建请求：位置 / 卡片 / 贴纸 / 链接卡片 / 小程序 / 富文档 / 日程，以及字段校验。

use crate::domain::content::policy::url_safety::is_safe_remote_url;
use crate::error::{CoreSdkError, ErrorCode, Result};
use std::collections::HashMap;

pub(super) fn validate_optional_remote_url(field: &'static str, value: Option<&str>) -> Result<()> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    validate_required_remote_url(field, value)
}

pub(super) fn validate_required_remote_url(field: &'static str, value: &str) -> Result<()> {
    if is_safe_remote_url(value) {
        return Ok(());
    }
    Err(CoreSdkError::localized(
        ErrorCode::InvalidParameter,
        format!("{field}.invalid_url"),
    ))
}

/// 位置坐标必须是有限数、纬度在 -90..=90、经度在 -180..=180，且不同时为 0。
///
/// (0, 0) 视为没有坐标：`LocationContent` 的经纬度不是 optional，未赋值解码出来就是 (0, 0)，
/// 接收端分不清「真在 (0, 0)」与「没有坐标」，所以发送端不产出它；(0, 100) 这样赤道上的点照常。
pub fn validate_coordinate(latitude: f64, longitude: f64) -> Result<()> {
    let valid = latitude.is_finite()
        && longitude.is_finite()
        && (-90.0..=90.0).contains(&latitude)
        && (-180.0..=180.0).contains(&longitude)
        && !(latitude == 0.0 && longitude == 0.0);
    if valid {
        Ok(())
    } else {
        Err(CoreSdkError::localized(
            ErrorCode::InvalidParameter,
            "sdk.message.location.invalid_coordinate",
        ))
    }
}

#[derive(Clone, Debug)]
pub struct BuildLocationRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub longitude: f64,
    pub latitude: f64,
    pub address: String,
    pub title: String,
    pub zoom: Option<u8>,
    pub snapshot_url: Option<String>,
    pub snapshot_local_path: Option<String>,
    pub channel_id: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BuildCardRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub id: String,
    pub card_type: String,
    pub title: String,
    pub subtitle: String,
    pub avatar: String,
    pub channel_id: Option<String>,
    /// `CardContent.attributes`, the card elem's `extra` (such as a shared
    /// person's `referrerId`); blank keys are dropped.
    pub attributes: Option<std::collections::HashMap<String, String>>,
}

#[derive(Clone, Debug)]
pub struct BuildStickerRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub sticker_id: String,
    pub channel_id: Option<String>,
    pub package_id: Option<String>,
    pub url: Option<String>,
    pub width: i32,
    pub height: i32,
    pub sticker_format: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BuildLinkCardRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub url: String,
    pub channel_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub thumbnail_url: Option<String>,
    pub site_name: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BuildMiniProgramRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub app_id: String,
    pub channel_id: Option<String>,
    pub title: Option<String>,
    pub page_path: Option<String>,
    pub thumbnail_url: Option<String>,
    pub extra: Option<HashMap<String, String>>,
}

#[derive(Clone, Debug)]
pub struct BuildRichDocRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub doc_json: String,
    pub content_schema: String,
    pub plain_text: String,
    pub channel_id: Option<String>,
    pub input_format: Option<String>,
    pub input_format_version: Option<i32>,
    pub source_payload: Option<HashMap<String, String>>,
    pub title: Option<String>,
    pub search_text: Option<String>,
    pub render_hints_json: Option<String>,
}

#[derive(Clone, Debug)]
pub struct BuildScheduleRequest {
    pub conversation_id: String,
    pub sender_id: String,
    pub schedule_id: String,
    pub title: String,
    pub channel_id: Option<String>,
    pub start_time_ms: i64,
    pub end_time_ms: i64,
    pub participant_user_ids: Option<Vec<String>>,
}

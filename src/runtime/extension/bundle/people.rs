//! `people.resolve`: display names and avatars of people the viewer may see.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use flare_im_plugin_sdk_protocol::bridge::{
    BridgeError, BridgeErrorCode, BridgePerson, PeopleResolveResult,
};
use serde_json::Value;

use crate::error::ErrorCode;
use crate::extension::capability::bundle::{self, broker::SessionContext};
use crate::runtime::extension::bundle::{BundleBridge, invalid};

/// Who `people.resolve` may name.
#[derive(Clone)]
pub(crate) struct BundlePeople {
    pub profiles: Arc<dyn crate::domain::UserReader>,
    pub participants: Option<Arc<dyn crate::domain::ConversationParticipantStore>>,
}

/// Members a conversation is read with for `people.resolve`.
const MAX_MEMBERS_READ: u32 = 2000;

// The gateway writes protobuf JSON without default fields, so the last page
// carries no `next_cursor` or `has_more`, and an empty one no `participants`.
#[derive(serde::Deserialize)]
struct BundleRosterPage {
    conversation_id: String,
    #[serde(default)]
    participants: Vec<BundleRosterMember>,
    #[serde(default)]
    next_cursor: String,
    #[serde(default)]
    has_more: bool,
}

#[derive(serde::Deserialize)]
struct BundleRosterMember {
    user_id: String,
    #[serde(default)]
    attributes: HashMap<String, String>,
}

impl BundleBridge {
    /// `people.resolve`: display names and avatars of people the viewer may see.
    /// In a conversation, use its member store and resolve missing members through
    /// the authenticated roster. Outside a conversation, use local membership and
    /// profiles. Private remark names never leave.
    pub(crate) async fn bundle_people(
        &self,
        context: &SessionContext,
        user_ids: &[String],
    ) -> std::result::Result<Value, BridgeError> {
        let people = self
            .people
            .clone()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?;
        let mut member_names = HashMap::new();
        let mut ids: Vec<String> = Vec::new();
        if let Some(conversation) = &context.conversation_id {
            let wanted: BTreeSet<&String> = user_ids.iter().collect();
            if let Some(store) = &people.participants {
                let members = store
                    .list(conversation, 0, MAX_MEMBERS_READ)
                    .await
                    .map_err(|e| bundle::broker::bridge_error_of(&e))?;
                for member in members {
                    if wanted.contains(&member.user_id) {
                        member_names.insert(member.user_id, member.nickname);
                    }
                }
            }
            let missing = wanted
                .into_iter()
                .filter(|id| !member_names.contains_key(*id))
                .collect::<BTreeSet<_>>();
            if !missing.is_empty() {
                match self
                    .bundle_roster_names(context, conversation, &missing)
                    .await
                {
                    Ok(names) => member_names.extend(names),
                    // On a transport failure, keep only the members already known locally.
                    // Authorization and response validation errors still fail closed.
                    Err(error)
                        if people.participants.is_some()
                            && matches!(
                                error.code,
                                BridgeErrorCode::Unavailable | BridgeErrorCode::Timeout
                            ) => {}
                    Err(error) => return Err(error),
                }
            }
            ids.extend(
                user_ids
                    .iter()
                    .filter(|id| member_names.contains_key(*id))
                    .cloned(),
            );
        } else {
            for id in user_ids {
                let shares = *id == context.viewer
                    || match &people.participants {
                        Some(store) => store.shares_conversation(id).await.unwrap_or(false),
                        None => false,
                    };
                if shares {
                    ids.push(id.clone());
                }
            }
        }
        let profiles = people
            .profiles
            .get_many(&ids)
            .await
            .map_err(|e| bundle::broker::bridge_error_of(&e))?;
        let mut out = Vec::new();
        for id in &ids {
            let profile = profiles.get(id);
            let name = [
                member_names.get(id).map(String::as_str),
                profile.map(|p| p.nickname.as_str()),
            ]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty());
            let Some(name) = name else { continue };
            out.push(BridgePerson {
                user_id: id.clone(),
                display_name: name.to_owned(),
                avatar: profile
                    .map(|p| p.avatar_url.clone())
                    .filter(|url| !url.is_empty()),
            });
        }
        serde_json::to_value(PeopleResolveResult { people: out })
            .map_err(|_| BridgeError::new(BridgeErrorCode::Internal))
    }

    pub(crate) async fn bundle_roster_names(
        &self,
        context: &SessionContext,
        conversation: &str,
        wanted: &BTreeSet<&String>,
    ) -> std::result::Result<HashMap<String, String>, BridgeError> {
        let http = self
            .http
            .as_ref()
            .ok_or_else(|| BridgeError::new(BridgeErrorCode::Unavailable))?;
        self.session_guard
            .run_with_user(|identity| async move {
                if identity.as_deref() != Some(context.viewer.as_str())
                    || context.app_id != self.app_id
                {
                    return Err(invalid());
                }
                let mut names = HashMap::new();
                let mut cursor = String::new();
                const PAGE_SIZE: u32 = 200;
                for _ in 0..MAX_MEMBERS_READ.div_ceil(PAGE_SIZE) {
                    let query = HashMap::from([
                        ("conversation_id".to_owned(), conversation.to_owned()),
                        ("limit".to_owned(), PAGE_SIZE.to_string()),
                        ("cursor".to_owned(), cursor.clone()),
                    ]);
                    let envelope: crate::infrastructure::transport::http::HttpApiResponse<
                        BundleRosterPage,
                    > = http
                        .get("/api/v1/conversations/participants", Some(&query))
                        .await?;
                    let page = crate::infrastructure::transport::http::unwrap_api_response(
                        envelope,
                        "plugin conversation roster",
                    )?;
                    if page.conversation_id != conversation
                        || page.participants.len() > PAGE_SIZE as usize
                    {
                        return Err(invalid());
                    }
                    for member in page.participants {
                        if wanted.contains(&member.user_id) {
                            let name = member
                                .attributes
                                .get("nickname")
                                .cloned()
                                .unwrap_or_default();
                            names.insert(member.user_id, name);
                        }
                    }
                    if names.len() == wanted.len() || !page.has_more {
                        break;
                    }
                    if page.next_cursor.is_empty() || page.next_cursor == cursor {
                        return Err(invalid());
                    }
                    cursor = page.next_cursor;
                }
                Ok(names)
            })
            .await
            .map_err(|error| {
                // The shared HTTP transport carries response status as metadata.
                // A generic server error may mask a denied roster, so never use
                // it to fall back to cached members.
                let status = error.as_localized().and_then(|e| {
                    e.params.and_then(|params| {
                        params
                            .get("httpStatus")
                            .and_then(|status| status.parse::<u16>().ok())
                    })
                });
                match (status, error.code()) {
                    (Some(401 | 403), _) => BridgeError::new(BridgeErrorCode::PermissionDenied),
                    (Some(502..=504), _) | (_, Some(ErrorCode::NetworkUnreachable)) => {
                        BridgeError::new(BridgeErrorCode::Unavailable)
                    }
                    _ => bundle::broker::bridge_error_of(&error),
                }
            })
    }
}

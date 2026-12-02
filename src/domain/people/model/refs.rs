#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct UserRef {
    pub user_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct MemberRef {
    pub conversation_id: String,
    pub user: UserRef,
}

impl crate::domain::ConversationParticipant {
    pub fn member_ref(&self, conversation_id: &str) -> MemberRef {
        MemberRef {
            conversation_id: conversation_id.into(),
            user: UserRef {
                user_id: self.user_id.clone(),
            },
        }
    }
}

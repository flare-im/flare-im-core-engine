//! Local profile and participant projections.

use super::IMClient;
use crate::application::commands::people::profile::{
    apply_participant_display, apply_user_profiles,
};
use crate::domain::{ParticipantDisplaySnapshot, UserProfile};
use crate::error::Result;

impl IMClient {
    /// 业务端**推送**用户资料(名称/头像)到本地身份缓存,并刷新受影响会话的展示。
    ///
    /// "读多写少"下身份的写入口:业务同步好友/用户(有变化时)调用本方法把变更写进缓存;
    /// 读路径(消息/会话)直接对缓存批量 join 渲染**当前身份**,无需逐条组装。缓存 miss 时
    /// 消息回退内嵌的发送时快照,再没有就是结构化的「无名」(`sender` / `title`),名字不会是裸 ID。
    /// `alias`(当前用户给这个人的私有标签,如好友备注)一并写入,人名解析链里排第一。
    ///
    /// IM core 不拥有用户身份;名字/头像的数据源由业务端提供(本方法 push,或 `ProfileProvider` pull)。
    pub async fn upsert_user_profiles(&self, mut profiles: Vec<UserProfile>) -> Result<()> {
        profiles.retain(|profile| !profile.user_id.trim().is_empty());
        if profiles.is_empty() {
            return Ok(());
        }
        let (stores, bus) = self.profile_projection_scope().await?;
        apply_user_profiles(&stores, &bus, &profiles).await
    }

    /// 业务端推送会话内成员昵称（业务层里的群昵称）：时间线与会话列表投影人名时，群与频道
    /// 会话里它排在别名之后、资料名之前。空昵称表示清除。受影响会话收到 `ConversationUpdated`；
    /// 打开中的这些会话的时间线只重读这些人发出的行。
    pub async fn upsert_participant_display_snapshots(
        &self,
        snapshots: Vec<ParticipantDisplaySnapshot>,
    ) -> Result<()> {
        let (stores, bus) = self.profile_projection_scope().await?;
        apply_participant_display(&stores, &bus, &snapshots).await
    }
}

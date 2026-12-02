use crate::domain::SyncCursorReader;
use crate::domain::timeline::model::{TimelineFreshness, TimelineSyncScope};
use crate::error::Result;

pub(crate) async fn read_checkpoint(
    cursors: &dyn SyncCursorReader,
    user_id: Option<&str>,
    scope: TimelineSyncScope<'_>,
) -> Result<TimelineFreshness> {
    let Some(user_id) = user_id.filter(|user_id| !user_id.is_empty()) else {
        return Ok(TimelineFreshness::default());
    };
    Ok(cursors
        .get_conversation_cursor(user_id, &scope.checkpoint_key())
        .await?
        .map(TimelineFreshness::from)
        .unwrap_or_default())
}

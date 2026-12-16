//! 游标已经越过的 seq 是历史：同步页再送来它们时只落库展示，不再触发业务处理。

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::domain::content::model::message_elem::{Elem, SystemElem};
use crate::domain::notification::port::{
    InboundNotificationView, NotificationHandleResult, NotificationHandler,
};
use crate::infrastructure::protocol::wire::content::elem_to_message_content;

const FACT: &str = "test.relation_established";

struct FactHandler(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl NotificationHandler for FactHandler {
    fn matches(&self, notification_type: &str) -> bool {
        notification_type == FACT
    }

    async fn handle(&self, _: &InboundNotificationView<'_>) -> NotificationHandleResult {
        self.0.fetch_add(1, Ordering::SeqCst);
        NotificationHandleResult::Handled
    }
}

fn fact_item(seq: u64) -> SyncSliceItem {
    let mut row = message(seq);
    row.content = Some(elem_to_message_content(&Elem::System(SystemElem {
        event_kind: FACT.into(),
        body: "fact".into(),
        data: Default::default(),
        payload: Vec::new(),
    })));
    SyncSliceItem {
        conversation_seq: seq,
        created_at: 0,
        payload: Some(ItemPayload::Message(row)),
    }
}

async fn stores_under_test() -> Vec<StoreProvider> {
    #[allow(unused_mut)]
    let mut stores = vec![in_memory_im_provider()];
    #[cfg(all(feature = "storage-sqlite", not(target_arch = "wasm32")))]
    stores.push(super::summary_tests::sqlite_stores().await);
    stores
}

#[tokio::test]
async fn a_batch_page_requested_before_a_tail_commit_reruns_only_facts_above_the_cursor() {
    for stores in stores_under_test().await {
        let handled = Arc::new(AtomicUsize::new(0));
        let (adapter, stores) = adapter_with_registry(
            stores,
            NotificationHandlerRegistry::with_handlers(vec![Arc::new(FactHandler(
                handled.clone(),
            ))]),
        )
        .await;

        // The batch catch-up read start 0; meanwhile opening the chat committed a cold-start tail.
        adapter
            .apply_single_page(
                &SyncRunContext::manual_single_conversation(),
                CONVERSATION,
                response(page(vec![message_item(9), message_item(10)], 10, false)),
                0,
                "",
            )
            .await
            .unwrap();
        assert_eq!(cursor(&stores).await, 10);

        // Then the batch page arrives from seq 1: the fact at 1 is history, the fact at 12 is new.
        let mut items = vec![fact_item(1)];
        items.extend((2..=11).map(message_item));
        items.push(fact_item(12));
        adapter
            .apply_single_page(
                &SyncRunContext::warm_start(),
                CONVERSATION,
                response(page(items, 12, false)),
                0,
                "",
            )
            .await
            .unwrap();

        assert_eq!(
            handled.load(Ordering::SeqCst),
            1,
            "only the fact above the cursor may run business handlers"
        );
        assert!(stores.messages.get("s1").await.unwrap().is_some());
        assert_eq!(cursor(&stores).await, 12);
    }
}

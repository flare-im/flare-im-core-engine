use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn request(file_id: &str, message_seq: i64) -> GetFileUrlHttpRequest {
    GetFileUrlHttpRequest {
        file_id: file_id.into(),
        expires_in: 3600,
        download: false,
        response_headers: HashMap::new(),
        conversation_id: if message_seq > 0 {
            "chat-1".into()
        } else {
            String::new()
        },
        message_seq,
    }
}

fn signed(calls: &AtomicUsize, valid_for_ms: Option<i64>) -> Result<GetFileUrlHttpResponse> {
    let n = calls.fetch_add(1, Ordering::SeqCst);
    Ok(GetFileUrlHttpResponse {
        url: format!("https://media.test/a.png?sig={n}"),
        cdn_url: None,
        expires_at: valid_for_ms
            .map(|ms| (chrono::Utc::now() + chrono::Duration::milliseconds(ms)).to_rfc3339()),
    })
}

#[tokio::test]
async fn the_same_request_gets_the_same_address_from_one_round_trip() {
    let memo = AccessMemo::default();
    let calls = AtomicUsize::new(0);
    let asked = request("f1", 7);
    let reads = (0..4).map(|_| {
        memo.get_or_fetch(&asked, || async {
            tokio::task::yield_now().await;
            signed(&calls, Some(1_800_000))
        })
    });
    let urls: Vec<String> = futures_util::future::join_all(reads)
        .await
        .into_iter()
        .map(|r| r.unwrap().url)
        .collect();
    assert!(urls.iter().all(|u| u == &urls[0]), "{urls:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // Another reference is another authorization, asked separately.
    memo.get_or_fetch(&request("f1", 8), || async {
        signed(&calls, Some(1_800_000))
    })
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn an_address_is_asked_again_once_most_of_its_validity_has_passed() {
    let memo = AccessMemo::default();
    let calls = AtomicUsize::new(0);
    let first = memo
        .get_or_fetch(&request("f2", 0), || async { signed(&calls, Some(100)) })
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(90)).await;
    let second = memo
        .get_or_fetch(&request("f2", 0), || async { signed(&calls, Some(100)) })
        .await
        .unwrap();
    assert_ne!(
        first.url, second.url,
        "an address past 80% of its validity was reused"
    );
    // Unsigned answers carry no validity and are never kept.
    for _ in 0..2 {
        memo.get_or_fetch(&request("f3", 0), || async { signed(&calls, None) })
            .await
            .unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_failed_round_trip_is_not_remembered() {
    let memo = AccessMemo::default();
    let failed = memo
        .get_or_fetch(&request("f4", 0), || async {
            Err(crate::error::CoreSdkError::general_error("offline"))
        })
        .await;
    assert!(failed.is_err());
    let calls = AtomicUsize::new(0);
    memo.get_or_fetch(&request("f4", 0), || async {
        signed(&calls, Some(1_800_000))
    })
    .await
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_memo_stays_bounded() {
    let memo = AccessMemo::default();
    let calls = AtomicUsize::new(0);
    for i in 0..(MAX_REMEMBERED + 10) {
        memo.get_or_fetch(&request(&format!("bulk-{i}"), 0), || async {
            signed(&calls, Some(1_800_000))
        })
        .await
        .unwrap();
    }
    assert!(memo.slots.lock().unwrap().len() <= MAX_REMEMBERED);
}

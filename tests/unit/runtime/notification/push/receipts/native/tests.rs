use super::*;

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flare-receipts-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn wait_for_receipt_save(receipts: &PushReceipts) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while receipts.pending_save.available_permits() == 0 {
            tokio::task::yield_now().await;
        }
        let _files = receipts.files.lock().await;
    })
    .await
    .unwrap();
}

fn payload(collapse: &str, seq: &str) -> BTreeMap<String, String> {
    [
        ("conversation_id", "c-1"),
        ("message_id", "m-9"),
        ("seq", seq),
        ("collapse_id", collapse),
        ("disposition", "loud"),
        ("title", "Bob"),
        ("body", "hello"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect()
}

/// 应用进程的回执：只记当前账号的，按（合并键、seq、通道）去重；正文不进回执。
#[tokio::test]
async fn app_receipts_are_owned_and_deduplicated() {
    let receipts = Arc::new(PushReceipts::default());
    receipts.record_app("fcm", &payload("c:1", "5"));
    assert!(receipts.lock().queue.is_empty(), "没有会话不记");
    receipts.set_owner("alice", "0");
    receipts.record_app("fcm", &payload("c:1", "5"));
    receipts.record_app("fcm", &payload("c:1", "5"));
    receipts.record_app("getui", &payload("c:1", "5"));
    receipts.record_app("fcm", &payload("c:1", "6"));
    let state = receipts.lock();
    assert_eq!(state.queue.len(), 3);
    let first = &state.queue[0].receipt;
    assert_eq!(first.path, "app");
    assert_eq!(first.seq, 5);
    assert_eq!(first.message_id, "m-9");
    let wire = serde_json::to_value(first).unwrap();
    assert!(wire.get("collapseId").is_some() && wire.get("receivedAtMs").is_some());
    assert!(!wire.to_string().contains("hello"), "正文不进回执");
}

/// 扩展日志：改名、读、删；坏行与认不得的通道跳过；与已有的去重。
#[tokio::test]
async fn the_extension_log_is_ingested_once() {
    let dir = temp_dir();
    std::fs::write(
                dir.join(EXTENSION_LOG),
                concat!(
                    r#"{"u":"alice","n":"0","c":"c-1","m":"m-9","s":123,"k":"c:abc","d":"loud","p":"apns","t":1731400000000}"#,
                    "\n",
                    "not json\n",
                    r#"{"u":"alice","n":"0","c":"c-1","s":1,"k":"c:abc","p":"webpush","t":1}"#,
                    "\n",
                    r#"{"u":"alice","n":"0","c":"c-1","m":"m-9","s":123,"k":"c:abc","d":"loud","p":"apns","t":1731400000001}"#,
                    "\n",
                ),
            )
            .unwrap();
    let receipts = PushReceipts::default();
    receipts.set_owner("alice", "0");
    assert_eq!(receipts.ingest(dir.clone()).await, 1);
    assert!(!dir.join(EXTENSION_LOG).exists());
    assert!(!dir.join(EXTENSION_LOG_READING).exists());
    assert_eq!(receipts.lock().queue[0].receipt.path, "extension");
    assert_eq!(receipts.ingest(dir.clone()).await, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 扩展日志里推送发给别的账号的行丢掉，没写账号的也丢掉；`default` 应用按默认应用算。
#[tokio::test]
async fn extension_lines_of_another_account_are_dropped() {
    let dir = temp_dir();
    std::fs::write(
                dir.join(EXTENSION_LOG),
                concat!(
                    r#"{"u":"alice","n":"0","c":"c-1","s":1,"k":"c:1","d":"loud","p":"apns","t":1}"#,
                    "\n",
                    r#"{"u":"bob","n":"0","c":"c-1","s":2,"k":"c:2","d":"loud","p":"apns","t":2}"#,
                    "\n",
                    r#"{"u":"alice","n":"7","c":"c-1","s":3,"k":"c:3","d":"loud","p":"apns","t":3}"#,
                    "\n",
                    r#"{"c":"c-1","s":4,"k":"c:4","d":"loud","p":"apns","t":4}"#,
                    "\n",
                    r#"{"u":"","n":"0","c":"c-1","s":5,"k":"c:5","d":"loud","p":"apns","t":5}"#,
                    "\n",
                    r#"{"u":" alice ","n":"default","c":"c-1","s":6,"k":"c:6","d":"loud","p":"apns","t":6}"#,
                    "\n",
                ),
            )
            .unwrap();
    let receipts = PushReceipts::default();
    receipts.set_owner("alice", "0");
    assert_eq!(receipts.ingest(dir.clone()).await, 2);
    let state = receipts.lock();
    let seqs: Vec<u64> = state
        .queue
        .iter()
        .map(|queued| queued.receipt.seq)
        .collect();
    assert_eq!(seqs, vec![1, 6], "只留发给 alice（默认应用）的");
    assert!(state.queue.iter().all(|queued| queued.user_id == "alice"));
    drop(state);
    assert!(
        !dir.join(EXTENSION_LOG).exists(),
        "别人的行读过也删掉，不留给下一个会话"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 队列最多 500 条，满了丢最旧的；落盘后换个实例读回来；换了账号丢掉别人的。
#[tokio::test]
async fn the_queue_is_bounded_and_persisted() {
    let root = temp_dir();
    let receipts = Arc::new(PushReceipts::default());
    receipts.set_root(root.clone()).await;
    receipts.set_owner("alice", "0");
    {
        let mut state = receipts.lock();
        for seq in 0..520 {
            let receipt = Receipt {
                conversation_id: "c-1".into(),
                message_id: String::new(),
                seq,
                collapse_id: "c:1".into(),
                disposition: "loud".into(),
                provider: "fcm".into(),
                path: "app".into(),
                received_at_ms: 0,
            };
            state.push("alice", "0", receipt);
        }
        assert_eq!(state.queue.len(), MAX_QUEUED);
        assert_eq!(state.queue[0].receipt.seq, 20, "最旧的先丢");
    }
    receipts.save(None).await;
    let reloaded = PushReceipts::default();
    reloaded.set_root(root.clone()).await;
    assert_eq!(reloaded.lock().queue.len(), MAX_QUEUED);
    reloaded.set_owner("bob", "0");
    assert!(reloaded.lock().queue.is_empty());
    wait_for_receipt_save(&reloaded).await;
    assert!(load_queue(&root.join(QUEUE_FILE)).is_empty());
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn extension_log_survives_a_failed_queue_write_and_imports_without_duplicates() {
    let root = temp_dir();
    let receipts = PushReceipts::default();
    receipts.set_root(root.clone()).await;
    let log = root.join(EXTENSION_LOG);
    let staged = root.join(EXTENSION_LOG_READING);
    let queue = root.join(QUEUE_FILE);
    let line = r#"{"u":"alice","n":"0","c":"c-1","s":1,"k":"c:1","p":"apns","t":1}"#;
    tokio::fs::write(&log, line).await.unwrap();
    assert_eq!(receipts.ingest(root.clone()).await, 0);
    assert!(log.exists());

    receipts.set_owner("alice", "0");
    tokio::fs::create_dir(&queue).await.unwrap();
    assert_eq!(receipts.ingest(root.clone()).await, 0);
    assert!(staged.exists());
    assert_eq!(receipts.lock().queue.len(), 1);

    tokio::fs::remove_dir(&queue).await.unwrap();
    assert_eq!(receipts.ingest(root.clone()).await, 0);
    assert!(!staged.exists());
    let reloaded = PushReceipts::default();
    reloaded.set_root(root.clone()).await;
    assert_eq!(reloaded.lock().queue.len(), 1);
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn an_import_waiting_for_disk_leaves_the_log_for_the_new_account() {
    let root = temp_dir();
    let receipts = PushReceipts::default();
    receipts.set_owner("alice", "0");
    let log = root.join(EXTENSION_LOG);
    let line = r#"{"u":"bob","n":"0","c":"c-1","s":1,"k":"c:1","p":"apns","t":1}"#;
    tokio::fs::write(&log, line).await.unwrap();
    let files = receipts.files.lock().await;
    let import = receipts.ingest(root.clone());
    tokio::pin!(import);
    assert!(futures::poll!(import.as_mut()).is_pending());
    receipts.set_owner("bob", "0");
    drop(files);

    assert_eq!(import.await, 0);
    assert!(log.exists());
    assert_eq!(receipts.ingest(root.clone()).await, 1);
    assert_eq!(receipts.lock().queue[0].user_id, "bob");
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[tokio::test]
async fn burst_saves_coalesce_and_restore_the_newest_rows_within_the_byte_budget() {
    let root = temp_dir();
    let receipts = Arc::new(PushReceipts::default());
    receipts.set_root(root.clone()).await;
    receipts.set_owner("alice", "0");
    let files = receipts.files.lock().await;
    for seq in 0..MAX_QUEUED {
        let mut push = payload(&"c".repeat(MAX_FIELD_LEN), &seq.to_string());
        push.insert("conversation_id".into(), "x".repeat(MAX_FIELD_LEN));
        push.insert("message_id".into(), "m".repeat(MAX_FIELD_LEN));
        receipts.record_app("apns", &push);
    }
    assert_eq!(receipts.pending_save.available_permits(), 0);
    drop(files);
    wait_for_receipt_save(&receipts).await;

    let reloaded = PushReceipts::default();
    reloaded.set_root(root.clone()).await;
    {
        let state = reloaded.lock();
        assert!(!state.queue.is_empty() && state.queue.len() < MAX_QUEUED);
        assert_eq!(
            state.queue.back().unwrap().receipt.seq + 1,
            u64::try_from(MAX_QUEUED).unwrap()
        );
        assert_eq!(
            state.queue.front().unwrap().receipt.seq + u64::try_from(state.queue.len()).unwrap(),
            u64::try_from(MAX_QUEUED).unwrap()
        );
    }
    tokio::fs::remove_dir_all(root).await.unwrap();
}

#[test]
fn a_retired_report_cannot_remove_another_accounts_receipt() {
    let context = Arc::new(crate::infrastructure::transport::http::HttpRequestContext::new());
    let generation = Arc::new(AtomicU64::new(1));
    let receipts = queued_for_flush("http://127.0.0.1:1", &context, &generation);
    let (sender, receipt) = {
        let state = receipts.lock();
        (
            state.sender.clone().unwrap(),
            state.queue[0].receipt.clone(),
        )
    };
    assert!(receipts.complete_report(&sender, std::slice::from_ref(&receipt), Sent::Accepted));
    generation.store(2, Ordering::Release);
    receipts.set_owner("bob", "0");
    assert!(receipts.lock().push("bob", "0", receipt.clone()));
    assert!(!receipts.complete_report(&sender, &[receipt], Sent::Accepted));
    assert_eq!(receipts.lock().queue.len(), 1);
}

const ACCEPTED: &str = r#"{"code":0,"data":{"accepted":1}}"#;
const EXPIRED: &str = r#"{"code":401,"reason":"TOKEN_EXPIRED","message":""}"#;

/// 本地的 Core API 替身：按顺序答 `replies`，记下每个请求带的 Authorization 头。
async fn scripted_core(
    replies: Vec<(u16, &'static str)>,
) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let header = |head: &str, wanted: &str| {
            head.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case(wanted)
                    .then(|| value.trim().to_owned())
            })
        };
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            // 请求头与正文都读完再答：正文没读完就关连接，客户端收到的可能是重置而不是答复。
            let (head_end, length) = loop {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0, "the request ended early");
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&request[..end]).to_string();
                    let length = header(&head, "content-length")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(0);
                    break (end + 4, length);
                }
            };
            while request.len() < head_end + length {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            let head = String::from_utf8_lossy(&request[..head_end]).to_string();
            seen.push(header(&head, "authorization").unwrap_or_default());
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
        seen
    });
    (url, server)
}

/// 续期换到一枚固定的新凭据。
struct FixedRenewal(&'static str);

#[async_trait::async_trait]
impl crate::infrastructure::transport::http::CoreBearerRenewal for FixedRenewal {
    async fn renew(&self) -> Option<String> {
        Some(self.0.to_owned())
    }
}

/// alice 排着一条回执、上报通道接在 `url` 上（共享上下文 `context`）的队列。
fn queued_for_flush(
    url: &str,
    context: &Arc<crate::infrastructure::transport::http::HttpRequestContext>,
    generation: &Arc<AtomicU64>,
) -> PushReceipts {
    let receipts = PushReceipts::default();
    receipts.set_owner("alice", "0");
    receipts.lock().push(
        "alice",
        "0",
        Receipt {
            conversation_id: "c-1".into(),
            message_id: "m-9".into(),
            seq: 1,
            collapse_id: "c:1".into(),
            disposition: "loud".into(),
            provider: "apns".into(),
            path: "extension".into(),
            received_at_ms: 1,
        },
    );
    receipts.attach(ReceiptSender {
        device_id: "d-1".into(),
        http: HttpClient::with_context(url, context.clone()).with_core_bearer(),
        user_id: "alice".into(),
        app_id: "0".into(),
        epoch: 1,
        generation: generation.clone(),
    });
    receipts
}

/// 上报用会话当前的凭据：装上通道之后刷新过的那枚，不是装上时的那枚。
#[tokio::test]
async fn the_flush_uses_the_current_credential() {
    let context = Arc::new(crate::infrastructure::transport::http::HttpRequestContext::new());
    context.set_auth_context("attach-token".into(), None).await;
    let generation = Arc::new(AtomicU64::new(1));
    let (url, server) = scripted_core(vec![(200, ACCEPTED)]).await;
    let receipts = queued_for_flush(&url, &context, &generation);
    context
        .set_auth_context("refreshed-token".into(), None)
        .await;
    receipts.flush().await;
    assert_eq!(
        server.await.unwrap(),
        vec!["Bearer refreshed-token".to_owned()]
    );
    assert!(receipts.lock().queue.is_empty());
}

/// 凭据过期：和别的 Core 请求一样续期一次，用新的再发，新的留在共享上下文里。
#[tokio::test]
async fn an_expired_credential_is_renewed_once() {
    let context = Arc::new(crate::infrastructure::transport::http::HttpRequestContext::new());
    context.set_auth_context("expired-token".into(), None).await;
    context
        .set_core_bearer_renewal(Some(Arc::new(FixedRenewal("fresh-token"))))
        .await;
    let generation = Arc::new(AtomicU64::new(1));
    let (url, server) = scripted_core(vec![(401, EXPIRED), (200, ACCEPTED)]).await;
    let receipts = queued_for_flush(&url, &context, &generation);
    receipts.flush().await;
    assert_eq!(
        server.await.unwrap(),
        vec![
            "Bearer expired-token".to_owned(),
            "Bearer fresh-token".to_owned()
        ]
    );
    assert!(receipts.lock().queue.is_empty());
    let client = HttpClient::with_context("http://127.0.0.1:1", context.clone());
    assert_eq!(
        client.current_core_bearer().await.as_deref(),
        Some("fresh-token")
    );
}

/// 续期也没换到新的：按 401 留着下次再报，只发了一次。
#[tokio::test]
async fn a_failed_renewal_keeps_the_batch() {
    let context = Arc::new(crate::infrastructure::transport::http::HttpRequestContext::new());
    context.set_auth_context("expired-token".into(), None).await;
    let generation = Arc::new(AtomicU64::new(1));
    let (url, server) = scripted_core(vec![(401, EXPIRED)]).await;
    let receipts = queued_for_flush(&url, &context, &generation);
    receipts.flush().await;
    assert_eq!(server.await.unwrap().len(), 1);
    assert_eq!(receipts.lock().queue.len(), 1);
}

/// 会话换代了：一条也不发，排着的留给同一账号的下一个会话。
#[tokio::test]
async fn another_generation_sends_nothing() {
    let context = Arc::new(crate::infrastructure::transport::http::HttpRequestContext::new());
    context
        .set_auth_context("next-account-token".into(), None)
        .await;
    let generation = Arc::new(AtomicU64::new(2));
    let receipts = queued_for_flush("http://127.0.0.1:1", &context, &generation);
    receipts.flush().await;
    assert_eq!(receipts.lock().queue.len(), 1);
}

/// 4xx 丢弃；401、408、429、5xx 与网络错误留着。
#[test]
fn errors_are_classified_by_status() {
    let status = |code: u16| {
        crate::infrastructure::transport::http::http_error_from_response_status(code, "")
    };
    assert_eq!(classify_error(&status(400)), Sent::Rejected);
    assert_eq!(classify_error(&status(403)), Sent::Rejected);
    assert_eq!(classify_error(&status(401)), Sent::Retry);
    assert_eq!(classify_error(&status(429)), Sent::Retry);
    assert_eq!(classify_error(&status(503)), Sent::Retry);
    assert_eq!(
        classify_error(&CoreSdkError::general_error("connection refused")),
        Sent::Retry
    );
}

use super::*;

#[test]
fn progress_is_persisted_in_five_point_steps_and_never_backwards() {
    // 逐块上报 0..=99：只有跨过 5 个百分点才落库
    let mut last = 0;
    let mut written = Vec::new();
    for next in 0..=99 {
        if progress_worth_persisting(last, next) {
            written.push(next);
            last = next;
        }
    }
    assert_eq!(
        written,
        vec![
            5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 95, 99
        ]
    );
    // 大跨步照写；完成必写；回退与重复不写
    assert!(progress_worth_persisting(0, 50));
    assert!(progress_worth_persisting(99, 100));
    assert!(progress_worth_persisting(97, 99));
    assert!(!progress_worth_persisting(50, 40));
    assert!(!progress_worth_persisting(99, 99));
}

#[tokio::test]
async fn blocked_progress_writes_coalesce_and_drain_before_finishing() {
    let worker = ProgressWorker(EventBus::new());
    let (committed, mut observed) = tokio::sync::mpsc::channel(4);
    let release = Arc::new(tokio::sync::Notify::new());
    let work = worker.start(Arc::new({
        let release = release.clone();
        move |percent| {
            let release = release.clone();
            let committed = committed.clone();
            Box::pin(async move {
                committed.send(percent).await.unwrap();
                if percent == 10 {
                    release.notified().await;
                }
                Ok(())
            })
        }
    }));
    (work.report)(10);
    assert_eq!(observed.recv().await, Some(10));
    (work.report)(20);
    (work.report)(25);
    (work.report)(35);
    release.notify_one();
    assert_eq!(observed.recv().await, Some(35));
    work.finish.await;
    (work.report)(65);
    assert_eq!(observed.recv().await, None);
}

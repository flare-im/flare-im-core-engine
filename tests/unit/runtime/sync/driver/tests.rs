use super::*;
use std::sync::Mutex;

struct RecordingConverger {
    order: Mutex<Vec<ConvergenceTarget>>,
    fail_on: Option<ConvergenceTarget>,
}

impl ConvergeTarget for RecordingConverger {
    fn converge<'a>(
        &'a self,
        target: ConvergenceTarget,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(async move {
            self.order.lock().unwrap().push(target.clone());
            if self.fail_on.as_ref() == Some(&target) {
                return Err(crate::error::CoreSdkError::system("boom"));
            }
            Ok(())
        })
    }
}

fn conv(id: &str) -> ConvergenceTarget {
    ConvergenceTarget::Conversation(id.to_string())
}

#[tokio::test]
async fn drains_in_attention_priority_order() {
    let mut s = ConvergenceScheduler::new(16);
    s.enqueue(conv("cold-1"));
    s.enqueue(conv("cold-2"));
    s.enqueue(conv("fg"));
    s.attention_mut().open_timeline("fg");
    s.attention_mut().set_visible(["cold-2"]); // cold-2 → P1，先于 cold-1(P3)

    let converger = RecordingConverger {
        order: Mutex::new(Vec::new()),
        fail_on: None,
    };
    let report = ConvergenceDriver::drain(&mut s, &converger, 1).await;

    assert_eq!(report.converged, 3);
    assert_eq!(report.failed, 0);
    // 顺序(concurrency=1)：fg(P0) → cold-2(P1) → cold-1(P3)
    assert_eq!(
        *converger.order.lock().unwrap(),
        vec![conv("fg"), conv("cold-2"), conv("cold-1")]
    );
    assert_eq!(s.pending_len(), 0);
}

#[tokio::test]
async fn failure_does_not_stop_remaining_targets() {
    let mut s = ConvergenceScheduler::new(16);
    s.enqueue(conv("a"));
    s.enqueue(conv("b"));
    let converger = RecordingConverger {
        order: Mutex::new(Vec::new()),
        fail_on: Some(conv("a")),
    };
    let report = ConvergenceDriver::drain(&mut s, &converger, 4).await;
    assert_eq!(report.converged, 1);
    assert_eq!(report.failed, 1);
    assert_eq!(converger.order.lock().unwrap().len(), 2);
}

#[test]
fn drains_ordered_targets_without_running_network_work() {
    let mut s = ConvergenceScheduler::new(16);
    s.enqueue(conv("cold"));
    s.enqueue(conv("visible"));
    s.enqueue(conv("fg"));
    s.attention_mut().open_timeline("fg");
    s.attention_mut().set_visible(["visible"]);

    let ordered = ConvergenceDriver::drain_ordered_targets(&mut s);

    assert_eq!(ordered, vec![conv("fg"), conv("visible"), conv("cold")]);
    assert_eq!(s.pending_len(), 0);
}

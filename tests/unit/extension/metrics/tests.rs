use super::*;

#[test]
fn recorder_keeps_diagnostics_snapshot_and_forwards_to_sink() {
    let external = Arc::new(InMemoryMetricsSink::default());
    let recorder = MetricsRecorder::enabled(Some(external.clone()));

    recorder.counter_with_labels(
        "send_total",
        &[
            MetricLabel::new("result", "ok"),
            MetricLabel::new("path", "queue"),
        ],
        2,
    );
    recorder.gauge("queue_depth", 3);
    recorder.histogram("send_latency_ms", 12.0);

    let snapshot = recorder.snapshot();
    assert_eq!(snapshot.counters["send_total{path=queue,result=ok}"], 2);
    assert_eq!(snapshot.gauges["queue_depth"], 3);
    assert_eq!(snapshot.histograms["send_latency_ms"].count, 1);

    assert_eq!(
        external.snapshot().counters["send_total{path=queue,result=ok}"],
        2
    );
}

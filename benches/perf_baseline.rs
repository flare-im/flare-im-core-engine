use criterion::{BenchmarkId, Criterion, Throughput, black_box, criterion_group, criterion_main};
use flare_im_core_engine::event::{MessageEvent, MessageEventType, SdkEventType};
use flare_im_core_engine::prelude::*;
use flare_im_core_engine::storage::{SeqRange, TimelineCoverage, in_memory_im_provider};
use prost::Message as ProstMessage;

#[path = "../tests/support/perf_message.rs"]
mod perf_message;

use perf_message::sample_proto_message;

fn sample_im_message(seq: u64) -> IMMessage {
    IMMessage::try_from(sample_proto_message(seq)).unwrap()
}

fn bench_event_bus_publish(c: &mut Criterion) {
    let mut group = c.benchmark_group("event_bus_publish_steady_state");
    for subscriber_count in [0usize, 1, 10, 100] {
        let bus = EventBus::new();
        let mut subscribers = (0..subscriber_count)
            .map(|_| bus.subscribe())
            .collect::<Vec<_>>();

        group.throughput(Throughput::Elements(1));
        group.bench_with_input(
            BenchmarkId::from_parameter(subscriber_count),
            &subscriber_count,
            |b, _| {
                b.iter(|| {
                    bus.publish(black_box(SdkEvent::Message(MessageEvent::Received {
                        message: Box::new(sample_im_message(1)),
                    })));
                    for subscriber in subscribers.iter_mut() {
                        black_box(subscriber.try_recv().expect("receiver active"));
                    }
                });
            },
        );
    }
    group.finish();
}

fn bench_event_filter_try_recv(c: &mut Criterion) {
    let bus = EventBus::new();
    let mut rx = bus.subscribe();

    c.benchmark_group("event_filter")
        .throughput(Throughput::Elements(1))
        .bench_function("try_recv_matching", |b| {
            b.iter(|| {
                bus.publish(SdkEvent::Message(MessageEvent::Received {
                    message: Box::new(sample_im_message(1)),
                }));
                black_box(rx.try_recv().expect("receiver active"));
            });
        });
}

fn bench_message_send_prepare(c: &mut Criterion) {
    c.benchmark_group("message_send")
        .throughput(Throughput::Elements(1))
        .bench_function("prepare_text_message", |b| {
            b.iter(|| {
                let mut message = sample_im_message(black_box(1));
                message.materialize_encoded_content_from_elem();
                let proto = message.to_proto();
                black_box(proto.encode_to_vec());
            });
        });
}

fn bench_message_store_save(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let stores = in_memory_im_provider();
    let messages = (0..100)
        .map(|i| sample_im_message(i + 1))
        .collect::<Vec<_>>();

    c.benchmark_group("message_send")
        .throughput(Throughput::Elements(messages.len() as u64))
        .bench_function("memory_store_save_batch_100", |b| {
            b.iter(|| {
                rt.block_on(async {
                    stores
                        .messages
                        .save_batch(black_box(messages.as_slice()))
                        .await
                        .expect("save batch");
                });
            });
        });
}

fn bench_message_send_local_pipeline(c: &mut Criterion) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let stores = in_memory_im_provider();
    let messages = (0..100)
        .map(|i| sample_im_message(i + 1))
        .collect::<Vec<_>>();

    c.benchmark_group("message_send")
        .throughput(Throughput::Elements(messages.len() as u64))
        .bench_function("local_prepare_store_encode_100", |b| {
            b.iter(|| {
                rt.block_on(async {
                    let mut prepared = Vec::with_capacity(messages.len());
                    for message in black_box(messages.as_slice()) {
                        let mut message = message.clone();
                        message.materialize_encoded_content_from_elem();
                        black_box(message.to_proto().encode_to_vec());
                        prepared.push(message);
                    }
                    stores
                        .messages
                        .save_batch(prepared.as_slice())
                        .await
                        .expect("save batch");
                });
            });
        });
}

fn bench_message_receive_batch(c: &mut Criterion) {
    let bus = EventBus::new();
    let mut rx = bus.subscribe_event_type(SdkEventType::Message(MessageEventType::Received));
    let messages = (0..100)
        .map(|i| sample_im_message(i + 1))
        .collect::<Vec<_>>();

    c.benchmark_group("message_receive")
        .throughput(Throughput::Elements(messages.len() as u64))
        .bench_function("event_bus_publish_and_drain_100", |b| {
            b.iter(|| {
                for message in messages.iter() {
                    bus.publish(SdkEvent::Message(MessageEvent::Received {
                        message: Box::new(message.clone()),
                    }));
                }
                for _ in 0..messages.len() {
                    black_box(rx.try_recv().expect("receiver active"));
                }
            });
        });
}

fn bench_sync_messages_thousand(c: &mut Criterion) {
    let bus = EventBus::new();
    let mut rx = bus.subscribe_event_type(SdkEventType::Message(MessageEventType::Received));
    let messages = (0..1000)
        .map(|i| sample_im_message(i + 1))
        .collect::<Vec<_>>();

    c.benchmark_group("sync_messages")
        .throughput(Throughput::Elements(messages.len() as u64))
        .bench_function("event_bus_publish_and_drain_1000", |b| {
            b.iter(|| {
                for message in messages.iter() {
                    bus.publish(SdkEvent::Message(MessageEvent::Received {
                        message: Box::new(message.clone()),
                    }));
                }
                for _ in 0..messages.len() {
                    black_box(rx.try_recv().expect("receiver active"));
                }
            });
        });
}

fn bench_event_json_serialization(c: &mut Criterion) {
    let message = sample_im_message(1);
    let batch = (0..1000)
        .map(|i| sample_im_message(i + 1))
        .collect::<Vec<_>>();

    let mut group = c.benchmark_group("event_json_serialization");
    group.throughput(Throughput::Elements(1));
    group.bench_function("message_received_payload", |b| {
        b.iter(|| {
            let payload = serde_json::json!({
                "type": "message.received",
                "payload": black_box(&message),
            });
            black_box(serde_json::to_string(&payload).expect("event payload serializes"));
        });
    });

    group.throughput(Throughput::Elements(batch.len() as u64));
    group.bench_function("sync_messages_1000_payload", |b| {
        b.iter(|| {
            let payload = serde_json::json!({
                "type": "message.received_batch",
                "messages": black_box(&batch),
            });
            black_box(serde_json::to_string(&payload).expect("event batch serializes"));
        });
    });
    group.finish();
}

fn bench_fragmented_timeline_coverage(c: &mut Criterion) {
    let mut group = c.benchmark_group("timeline_coverage");
    for count in [100, 1_000] {
        let fragments = (0..count)
            .map(|index| {
                let seq = (index * 37 % count) * 3 + 1;
                SeqRange::new(seq, seq).expect("positive sequence")
            })
            .collect::<Vec<_>>();
        group.throughput(Throughput::Elements(count));
        group.bench_function(BenchmarkId::new("normalize_fragments", count), |b| {
            b.iter(|| {
                black_box(TimelineCoverage::from_ranges(black_box(
                    fragments.iter().copied(),
                )))
            });
        });
    }
    group.finish();
}

criterion_group!(
    perf_baseline,
    bench_event_bus_publish,
    bench_event_filter_try_recv,
    bench_message_send_prepare,
    bench_message_store_save,
    bench_message_send_local_pipeline,
    bench_message_receive_batch,
    bench_sync_messages_thousand,
    bench_event_json_serialization,
    bench_fragmented_timeline_coverage,
);
criterion_main!(perf_baseline);

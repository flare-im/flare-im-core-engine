use std::collections::HashMap;

use criterion::{Criterion, Throughput, black_box};
use flare_proto::common::data_packet::Payload as DataPacketPayload;
use flare_proto::common::{CustomData, DataPacket};
use prost::Message as ProstMessage;

use super::ProtobufCodec;

#[path = "../../../../support/perf_message.rs"]
mod perf_message;

use perf_message::sample_proto_message;

#[test]
#[ignore = "run explicitly to measure the decoder"]
fn benchmark_downlink_decoder() {
    let mut c = Criterion::default().without_plots();
    let data_packet = DataPacket {
        payload: Some(DataPacketPayload::UserCustom(CustomData {
            r#type: "im.message.send".to_string(),
            payload: sample_proto_message(1).encode_to_vec(),
            attributes: HashMap::new(),
        })),
    };
    let encoded = data_packet.encode_to_vec();
    let codec = ProtobufCodec;

    let mut group = c.benchmark_group("protocol_codec");
    group.throughput(Throughput::Bytes(encoded.len() as u64));
    group.bench_function("decode_data_packet", |b| {
        b.iter(|| {
            black_box(
                codec
                    .decode_server(black_box(encoded.as_slice()))
                    .expect("data packet decodes"),
            );
        });
    });
    group.finish();
    c.final_summary();
}

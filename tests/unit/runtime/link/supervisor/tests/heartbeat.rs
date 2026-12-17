//! 宿主给的链路参数、按服务端上限学后台心跳、后台建连只走 WebSocket、上报带心跳间隔。

use super::super::connect::link_protocols;
use super::*;
use crate::domain::link::model::LinkPolicy;
use crate::runtime::link::ProtocolMode;

const POLICY: LinkPolicy = LinkPolicy {
    heartbeat: LinkHeartbeat {
        interval: Duration::from_secs(45),
        timeout: Duration::from_secs(135),
        background_interval: Duration::from_secs(150),
    },
    race_stagger: Duration::from_millis(800),
    allow_resident_link: true,
};

fn secs(value: u64) -> Option<Duration> {
    Some(Duration::from_secs(value))
}

/// 等到上报过 `count` 次设备状态，返回最后一次带的心跳间隔。
async fn last_interval_after(h: &Harness, count: usize) -> Option<Duration> {
    h.wait_driver("the device state report", SHORT, |driver| {
        driver.reports().len() >= count
    })
    .await;
    h.driver.report_intervals().last().copied().flatten()
}

/// 宿主给的心跳节奏与竞速间隔进下一条连接的目标；上报带此刻用的间隔（前台报前台间隔，后台报后台
/// 间隔）。关系不成立的策略被拒，原来的照旧。
#[tokio::test]
async fn the_host_policy_reaches_the_next_link_and_its_reports() {
    let h = harness_on("pc");
    let connection = h.link.connection().clone();
    connection.set_link_policy(POLICY).unwrap();
    let mut inconsistent = POLICY;
    inconsistent.heartbeat.timeout = Duration::from_secs(60);
    assert!(connection.set_link_policy(inconsistent).is_err());
    assert_eq!(connection.link_policy(), POLICY);

    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    let targets = h.driver.targets();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].heartbeat, POLICY.heartbeat);
    assert_eq!(targets[0].stagger, POLICY.race_stagger);
    assert_eq!(last_interval_after(&h, 1).await, secs(45));

    h.link.app_state(false).await;
    assert_eq!(last_interval_after(&h, 2).await, secs(150));
    h.link.app_state(true).await;
    assert_eq!(last_interval_after(&h, 3).await, secs(45));
}

/// 手机上这张网学到 390 秒：建连时按它取，收到 CONNECT_ACK 后按服务端上限退；进后台报的就是这条
/// 连接用的后台间隔。
async fn background_interval_on_a_learned_network(
    protocol: TransportProtocol,
    server_cap_sec: Option<u32>,
) -> Option<Duration> {
    let h = harness_on("android");
    let connection = h.link.connection().clone();
    connection.report_network(true, Some("wifi"), Some("home"));
    connection
        .heartbeat_learning
        .extend(connection.net(), 120, 360, 540, 0);
    let mut report = ok_report();
    report.protocol = protocol;
    report.ack.max_heartbeat_interval_sec = server_cap_sec;
    h.driver.script([Ok(report)]);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    assert_eq!(
        h.driver.targets()[0].heartbeat.background_interval,
        Duration::from_secs(390)
    );
    h.link.app_state(false).await;
    last_interval_after(&h, 2).await
}

/// 学习上限是 540 秒与服务端声明的上限中较小的那个，旧服务端没声明时 240 秒；QUIC 链路不学，后台用
/// 策略的后台间隔。
#[tokio::test]
async fn the_learned_interval_is_held_to_the_server_cap_and_quic_does_not_learn() {
    use TransportProtocol::{QUIC, WebSocket};

    assert_eq!(
        background_interval_on_a_learned_network(WebSocket, Some(600)).await,
        secs(390)
    );
    assert_eq!(
        background_interval_on_a_learned_network(WebSocket, Some(300)).await,
        secs(300)
    );
    assert_eq!(
        background_interval_on_a_learned_network(WebSocket, None).await,
        secs(240)
    );
    assert_eq!(
        background_interval_on_a_learned_network(QUIC, Some(600)).await,
        secs(120)
    );
}

/// 后台心跳拉长了：服务端按声明的间隔放宽空闲期限，所以带新间隔再报一次。
#[tokio::test]
async fn a_lengthened_background_heartbeat_is_reported_again() {
    let h = harness_on("android");
    h.link
        .connection()
        .report_network(true, Some("wifi"), Some("office"));
    let mut report = ok_report();
    report.ack.max_heartbeat_interval_sec = Some(600);
    h.driver.script([Ok(report)]);
    h.link.start("alice", Tokens::new("t1", [])).await.unwrap();
    h.link.app_state(false).await;
    assert_eq!(last_interval_after(&h, 2).await, secs(120));

    let epoch = h.current_epoch();
    for _ in 0..3 {
        h.link.signals().send(LinkSignal::Beat { epoch });
    }
    assert_eq!(last_interval_after(&h, 3).await, secs(150));
    assert_eq!(h.driver.reports().len(), 3, "数着的心跳不重报");
}

/// 竞速模式下后台发起的新连接只用 WebSocket；前台照旧 QUIC 优先。宿主明确选了 QUIC 的照它。
#[test]
fn a_background_connection_races_on_websocket_only() {
    use TransportProtocol::{QUIC, WebSocket};

    let endpoints = CoreEndpoints {
        base_url: "https://fixture.example".into(),
        websocket_url: "wss://fixture.example/ws".into(),
        quic_url: Some("quic://fixture.example:443".into()),
        media_base_url: None,
        service_base_urls: Default::default(),
    };
    let kinds = |mode, foreground, quic_built| -> Vec<TransportProtocol> {
        link_protocols(mode, foreground, &endpoints, quic_built)
            .into_iter()
            .map(|(protocol, _)| protocol)
            .collect()
    };
    assert_eq!(kinds(ProtocolMode::Race, true, true), vec![QUIC, WebSocket]);
    assert_eq!(kinds(ProtocolMode::Race, false, true), vec![WebSocket]);
    assert_eq!(kinds(ProtocolMode::Quic, false, true), vec![QUIC]);
    assert_eq!(kinds(ProtocolMode::WebSocket, true, true), vec![WebSocket]);
    assert_eq!(kinds(ProtocolMode::Race, true, false), vec![WebSocket]);
}

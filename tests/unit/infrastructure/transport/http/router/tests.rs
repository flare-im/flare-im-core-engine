use super::*;

/// §3.9 重试表逐格。
#[test]
fn retry_table() {
    use HttpFailure::*;
    use MethodSafety::*;
    for safety in [Idempotent, KeyedWrite, UnkeyedWrite] {
        assert_eq!(
            retry_decision(safety, ConnectPhase),
            HttpRetry::AfterEndpointReplacement,
            "请求没发出去，任何方法都能换接入点重试"
        );
        assert_eq!(
            retry_decision(safety, NoNetworkRoute),
            HttpRetry::AfterEndpointReplacement
        );
        assert_eq!(
            retry_decision(safety, Tls),
            HttpRetry::AfterEndpointReplacement,
            "证书或钉扎不符时请求也没发出去，换接入点"
        );
    }
    for safety in [Idempotent, KeyedWrite] {
        assert_eq!(
            retry_decision(
                safety,
                Overloaded {
                    retry_after_ms: Some(2_000)
                }
            ),
            HttpRetry::AfterOverload { delay_ms: 2_000 },
            "过载原地等，不换入口"
        );
    }
    assert_eq!(
        retry_decision(Idempotent, Uncertain),
        HttpRetry::AfterEndpointReplacement
    );
    assert_eq!(
        retry_decision(KeyedWrite, Uncertain),
        HttpRetry::AfterEndpointReplacement
    );
    assert_eq!(
        retry_decision(UnkeyedWrite, Uncertain),
        HttpRetry::Uncertain,
        "不带键的 POST 结果未知时绝不重发"
    );
    assert_eq!(
        retry_decision(Idempotent, BadGateway),
        HttpRetry::AfterBackoff {
            delay_ms: BAD_GATEWAY_BACKOFF_MS
        }
    );
    assert_eq!(retry_decision(UnkeyedWrite, BadGateway), HttpRetry::GiveUp);
    assert_eq!(
        retry_decision(
            Idempotent,
            Overloaded {
                retry_after_ms: Some(60_000)
            }
        ),
        HttpRetry::GiveUp,
        "要等太久就把过载报给调用方"
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn socket_without_a_network_route_is_distinct_from_a_refused_endpoint() {
    use std::io::{Error, ErrorKind};

    assert!(is_local_network_failure(&Error::from(
        ErrorKind::NetworkUnreachable
    )));
    assert!(is_local_network_failure(&Error::from(
        ErrorKind::NetworkDown
    )));
    assert!(!is_local_network_failure(&Error::from(
        ErrorKind::ConnectionRefused
    )));
}

#[test]
fn overload_never_replays_an_unkeyed_write_even_with_retry_after() {
    for method in ["POST", "PATCH"] {
        let safety = method_safety(method, false);
        for retry_after in [None, Some("0"), Some("1"), Some("60")] {
            for (status, reason) in [(429, None), (503, Some("OVERLOADED"))] {
                let failure = classify_status(status, retry_after, reason).unwrap();
                assert_eq!(
                    retry_decision(safety, failure),
                    HttpRetry::GiveUp,
                    "{method} without a replay key must return the first overload response"
                );
            }
        }
    }
}

/// 钉扎不符、证书不受信任要认成 TLS 失败；普通的连不上不算。最外层（带 URL）不参与判断。
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn tls_failures_are_recognised_in_the_error_chain() {
    #[derive(Debug)]
    struct Layer {
        text: &'static str,
        source: Option<Box<Layer>>,
    }
    impl std::fmt::Display for Layer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.text)
        }
    }
    impl std::error::Error for Layer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            self.source
                .as_deref()
                .map(|layer| layer as &(dyn std::error::Error + 'static))
        }
    }
    let chain = |outer: &'static str, inner: &'static str| Layer {
        text: outer,
        source: Some(Box::new(Layer {
            text: "client error (Connect)",
            source: Some(Box::new(Layer {
                text: inner,
                source: None,
            })),
        })),
    };
    assert!(is_tls_failure(&chain(
        "error sending request for url (https://ap-1.example/ping)",
        "unexpected error: TLS certificate pin mismatch; leaf AAAA",
    )));
    assert!(is_tls_failure(&chain(
        "error sending request",
        "invalid peer certificate: UnknownIssuer",
    )));
    assert!(!is_tls_failure(&chain(
        "error sending request",
        "tcp connect error: Connection refused (os error 61)",
    )));
    assert!(
        !is_tls_failure(&chain(
            "error sending request for url (https://certificate.example/)",
            "tcp connect error: Connection refused (os error 61)",
        )),
        "the outer error carries the URL and is not inspected"
    );
}

/// 怎么都解析不完：建连时限到了，错误是连接阶段的超时。
#[cfg(not(target_arch = "wasm32"))]
struct NeverResolves;

#[cfg(not(target_arch = "wasm32"))]
impl reqwest::dns::Resolve for NeverResolves {
    fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(std::future::pending())
    }
}

/// 放弃等待的过载交给调用方时是 `OVERLOADED`，带服务端给的等待时间，HTTP 元数据保留。
#[test]
fn a_given_up_overload_is_reported_as_overloaded_with_its_wait() {
    let error = overloaded_error(
        crate::infrastructure::transport::http::http_error_from_response_status(
            429,
            r#"{"code":6005,"reason":"OVERLOADED"}"#,
        ),
        Some(30_000),
    );
    assert_eq!(error.code(), Some(ErrorCode::Overloaded));
    assert_eq!(crate::error::retry_after_ms(&error), Some(30_000));
    let params = error.as_localized().and_then(|error| error.params).unwrap();
    assert_eq!(params.get("httpStatus").map(String::as_str), Some("429"));
    assert_eq!(
        params.get("machineReason").map(String::as_str),
        Some("OVERLOADED")
    );
    let without_wait = overloaded_error(
        crate::infrastructure::transport::http::http_error_from_response_status(429, ""),
        None,
    );
    assert_eq!(crate::error::retry_after_ms(&without_wait), None);
}

#[test]
fn methods_and_statuses_are_classified() {
    assert_eq!(method_safety("get", false), MethodSafety::Idempotent);
    assert_eq!(method_safety("DELETE", false), MethodSafety::Idempotent);
    assert_eq!(method_safety("POST", true), MethodSafety::KeyedWrite);
    assert_eq!(method_safety("POST", false), MethodSafety::UnkeyedWrite);
    let mut headers = HashMap::new();
    assert!(!has_idempotency_key(&headers));
    headers.insert(
        "idempotency-key".to_owned(),
        crate::infrastructure::transport::http::new_idempotency_key(),
    );
    assert!(has_idempotency_key(&headers));

    assert_eq!(
        classify_status(429, Some("3"), None),
        Some(HttpFailure::Overloaded {
            retry_after_ms: Some(3_000)
        })
    );
    assert_eq!(
        classify_status(503, None, Some("OVERLOADED")),
        Some(HttpFailure::Overloaded {
            retry_after_ms: None
        })
    );
    assert_eq!(
        classify_status(502, None, None),
        Some(HttpFailure::BadGateway)
    );
    assert_eq!(classify_status(404, None, None), None);
    assert_eq!(parse_retry_after_ms("Wed, 21 Oct 2015 07:28:00 GMT"), None);
}

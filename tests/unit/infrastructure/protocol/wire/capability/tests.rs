use super::*;
use flare_im_core_protocol_grpc::capability::{
    CapabilityDispatchResult, DispatchCapabilityResponse,
};

#[test]
fn a_successful_rpc_requires_valid_json_when_result_is_present() {
    let response = |result_json: &str| DispatchCapabilityResponse {
        result: Some(CapabilityDispatchResult {
            success: true,
            result_json: result_json.into(),
            ..Default::default()
        }),
    };
    assert!(CapabilityReply::try_from(response("{")).is_err());
    assert_eq!(
        CapabilityReply::try_from(response("")).unwrap().data,
        serde_json::Value::Null
    );
    assert_eq!(
        CapabilityReply::try_from(response("{\"ok\":true}"))
            .unwrap()
            .data,
        serde_json::json!({ "ok": true })
    );
}

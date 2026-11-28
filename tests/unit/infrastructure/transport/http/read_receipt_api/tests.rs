use super::*;

#[test]
fn wire_pages_decode_from_core_shapes() {
    let summaries: HttpApiResponse<SummariesData> =
        crate::domain::content::policy::json::from_value(serde_json::json!({
            "code": 0,
            "data": {"conversation_id": "g1", "available": true, "summaries": [
                {"server_msg_id": "s1", "read_count": 2, "unread_count": 3, "total": 5}]}
        }))
        .unwrap();
    let data = unwrap_api_response(summaries, "x").unwrap();
    assert!(data.available);
    assert_eq!(data.summaries[0].summary().unread_count, 3);
    let readers: HttpApiResponse<ReadersData> = crate::domain::content::policy::json::from_value(serde_json::json!({
            "code": 0,
            "data": {"conversation_id": "g1", "server_msg_id": "s1", "available": true,
                     "summary": null, "user_ids": ["u1", "u2"], "next_cursor": "", "has_more": false}
        }))
        .unwrap();
    let data = unwrap_api_response(readers, "x").unwrap();
    assert!(data.summary.is_none());
    assert_eq!(data.user_ids.len(), 2);
}

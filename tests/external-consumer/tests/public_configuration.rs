use flare_im_core_engine::content::message_builder::{
    MessageBuilder, MessageBuilderService, validate_coordinate,
};
use flare_im_core_engine::prelude::SdkConfig;

#[test]
fn public_configuration_and_message_factories_supply_the_platform_values() {
    let config = SdkConfig {
        device_id: None,
        ..SdkConfig::default()
    };
    let configured = SdkConfig::builder().device_id("host-device").build();

    assert!(!config.effective_device_id().is_empty());
    assert_eq!(
        config.effective_device_id(),
        SdkConfig::default().effective_device_id()
    );
    assert_eq!(configured.effective_device_id(), "host-device");

    let _service: MessageBuilderService = MessageBuilderService;
    validate_coordinate(31.23, 121.47).unwrap();
    assert!(validate_coordinate(0.0, 0.0).is_err());
    let message = MessageBuilder::text("conversation", "alice", "hello").unwrap();
    assert!(message.created_at > 0);
    assert_eq!(message.client_msg_id.len(), 32);
}

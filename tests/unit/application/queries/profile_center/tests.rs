use super::*;

#[test]
fn summary_normalization_trims_and_never_names_the_user_by_id() {
    let summary = ProfileCenterSummary {
        avatar_url: Some(" ".to_owned()),
        bio: Some(" hello ".to_owned()),
        ..ProfileCenterSummary::new(" user-1 ")
    }
    .normalized();

    assert_eq!(summary.user_id, "user-1");
    assert_eq!(
        summary.name,
        DisplayName::unnamed(NameEntity::Person, "user-1"),
        "the name never falls back to the user id"
    );
    assert_eq!(summary.avatar_url, None);
    assert_eq!(summary.bio.as_deref(), Some("hello"));
}

#[test]
fn summary_name_follows_the_person_name_chain() {
    let named = ProfileCenterSummary::new("user-1")
        .with_name_from(&UserProfile::new("user-1").with_nickname(" Hugo "));
    assert_eq!(
        named.name,
        DisplayName::named("Hugo", crate::domain::NameSource::Profile)
    );
    let id_named = ProfileCenterSummary::new("user-1")
        .with_name_from(&UserProfile::new("user-1").with_nickname("user-1"));
    assert_eq!(
        id_named.name,
        DisplayName::unnamed(NameEntity::Person, "user-1")
    );
}

#[test]
fn default_contract_contains_destructive_logout_action() {
    let contract = ProfileCenterContract::new(ProfileCenterSummary::new("u1"));
    let logout = contract
        .actions
        .iter()
        .find(|action| action.key == "session.logout")
        .expect("logout action");

    assert!(logout.enabled);
    assert!(logout.destructive);
    assert_eq!(logout.kind, ProfileCenterActionKind::Logout);
}

use discord::{
    faces::{Context, Kind, face},
    model::Message,
};
use glaze_plugin_sdk::View;

#[test]
fn connection_actions_follow_account_and_application_state() {
    let messages = [Message {
        author: "Ada".into(),
        ..Default::default()
    }];
    for connected in [false, true] {
        for can_connect in [false, true] {
            let face = face(
                Context {
                    call: None,
                    messages: &messages,
                    pins: &[],
                    connected,
                    can_connect,
                    saved_login: connected,
                    connecting: false,
                    busy: false,
                    notice: None,
                    now: 0,
                },
                Kind::Chats,
                false,
            );
            let View::Panel { menu, link, .. } = face.body else {
                panic!()
            };
            assert_eq!(
                menu.as_ref().map(|c| c.action.as_str()),
                connected.then_some("forget")
            );
            assert_eq!(
                link.as_ref().map(|c| c.action.as_str()),
                (can_connect && !connected).then_some("authorize")
            );
        }
    }
}

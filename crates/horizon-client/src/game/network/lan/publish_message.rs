//! The port a world is published on, as a copy-on-click link
//! (`ComponentUtils.copyOnClickText`): Open to LAN (`WorldOptionsScreen.publish`).
//! `/publish`'s own message (`PublishCommand.getSuccessMessage`) lives with the
//! command, in `horizon_gameplay::commands::publish`.
use horizon_client::{lan::discovery::LocalNetwork, text::Text};

/// `WorldOptionsScreen.publish`, and the same message when the world is opened
/// through `lan_open`.
pub(in crate::game) fn lan_started(port: i32) -> Text {
    Text::translate(
        "menu.multiplayerOptions.publish.started.lan",
        &[Text::copyable(port.to_string())],
    )
}

/// Horizon on phones, after [`lan_started`]: the addresses players on this
/// phone's Wi-Fi or hotspot type in Direct Connect, as copy-on-click links.
/// Phones don't always hear each other's LAN announcements, so the address
/// is the sure way in. None on computers, where vanilla's message stands
/// alone, and when the phone is on no local network.
pub(in crate::game) fn join_hint(port: u16) -> Option<Text> {
    if cfg!(all(
        feature = "horizon-extras",
        any(target_os = "android", target_os = "ios")
    )) {
        join_hint_on(port, &horizon_client::lan::discovery::local_networks())
    } else {
        None
    }
}

fn join_hint_on(port: u16, networks: &[LocalNetwork]) -> Option<Text> {
    let mut addresses = Text::empty();
    for (i, network) in networks.iter().enumerate() {
        if i > 0 {
            addresses.push(Text::literal(", "));
        }
        addresses.push(Text::copyable(format!("{}:{port}", network.ip)));
    }
    (!networks.is_empty()).then(|| Text::translate("horizon.lan.join_at", &[addresses]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::{
        lang::{self, Language, ResourceSource},
        text::{ClickEvent, GREEN},
    };

    /// The template, so the test needs no prepared resources.
    struct Vanilla;
    impl ResourceSource for Vanilla {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            (path == "assets/minecraft/lang/en_us.json").then(|| {
                br#"{
                    "menu.multiplayerOptions.publish.started.lan": "This world is now open to LAN. The port number is %s",
                    "horizon.lan.join_at": "Players on this Wi-Fi or hotspot join at %s",
                    "chat.square_brackets": "[%s]"
                }"#
                .to_vec()
            })
        }
    }

    /// The link a click copies and a Shift-click types, and only it: the
    /// sentence around it has no click.
    #[test]
    fn the_published_port_is_a_copy_on_click_link() {
        lang::scoped(Language::load(&[&Vanilla], "en_us"), || {
            let message = lan_started(25565);
            let port = "25565";
            let link = message
                .spans
                .iter()
                .find(|span| span.style.click.is_some())
                .unwrap_or_else(|| panic!("{} has no link", message.plain()));
            assert_eq!(
                link.style.click,
                Some(ClickEvent::CopyToClipboard(port.into()))
            );
            assert_eq!(link.style.insertion.as_deref(), Some(port));
            assert_eq!(link.style.color, Some(GREEN));
            assert_eq!(
                link.style.hover.as_deref().map(Text::plain),
                Some("chat.copy.click".to_owned())
            );
            assert!(
                message.plain().contains(&format!("[{port}]")),
                "{}",
                message.plain()
            );
        });
    }

    /// Every local network's address and the port, each a link of its own;
    /// nothing when the phone is on no network.
    #[test]
    fn the_join_hint_lists_each_address_with_the_port() {
        lang::scoped(Language::load(&[&Vanilla], "en_us"), || {
            assert!(join_hint_on(25565, &[]).is_none());
            let network = |ip: [u8; 4]| LocalNetwork {
                interface: String::new(),
                ip: ip.into(),
                broadcast: None,
            };
            let hint = join_hint_on(51234, &[network([192, 168, 43, 1]), network([10, 0, 0, 7])])
                .expect("a hint");
            assert_eq!(
                hint.plain(),
                "Players on this Wi-Fi or hotspot join at [192.168.43.1:51234], [10.0.0.7:51234]"
            );
            let links: Vec<_> = hint
                .spans
                .iter()
                .filter_map(|span| span.style.click.clone())
                .collect();
            assert_eq!(
                links,
                [
                    ClickEvent::CopyToClipboard("192.168.43.1:51234".into()),
                    ClickEvent::CopyToClipboard("10.0.0.7:51234".into()),
                ]
            );
        });
    }
}

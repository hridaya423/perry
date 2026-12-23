use super::{Notification, NotificationResponse};

pub(crate) fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\n' | '\t') => {}
            c => escaped.push(c),
        }
    }
    escaped
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (byte as char).to_string(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = text.get(index + 1..index + 3)?;
            decoded.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

pub(crate) fn activation_arguments(notification_id: &str, action_id: Option<&str>) -> String {
    match action_id {
        Some(action) => format!("notification={}&action={}", percent_encode(notification_id), percent_encode(action)),
        None => format!("notification={}", percent_encode(notification_id)),
    }
}

pub(crate) fn parse_activation(arguments: &str) -> Option<NotificationResponse> {
    let mut notification_id = None;
    let mut action_id = None;
    for pair in arguments.split('&') {
        match pair.split_once('=')? {
            ("notification", value) => notification_id = Some(percent_decode(value)?),
            ("action", value) => action_id = Some(percent_decode(value)?),
            _ => return None,
        }
    }
    Some(NotificationResponse { notification_id: notification_id?, action_id })
}

pub(crate) fn toast_xml(notification: &Notification) -> String {
    let actions: String = notification
        .actions
        .iter()
        .map(|action| {
            format!(
                r#"<action content="{}" arguments="{}" activationType="foreground"/>"#,
                xml_escape(&action.title),
                xml_escape(&activation_arguments(&notification.id, Some(&action.id)))
            )
        })
        .collect();
    let actions = if actions.is_empty() { String::new() } else { format!("<actions>{actions}</actions>") };
    format!(
        r#"<toast launch="{}"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{actions}</toast>"#,
        xml_escape(&activation_arguments(&notification.id, None)),
        xml_escape(&notification.title),
        xml_escape(&notification.body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifier::NotificationAction;

    fn approval() -> Notification {
        Notification {
            id: "task 1/&x".into(),
            title: "Approve <b>\"rm\"</b> & go".into(),
            body: "Perry wants to run it.\u{7}".into(),
            actions: vec![
                NotificationAction { id: "perry.background.approve".into(), title: "Approve".into() },
                NotificationAction { id: "perry.background.deny".into(), title: "Deny".into() },
            ],
        }
    }

    #[test]
    fn toast_xml_escapes_every_text_and_round_trips_its_arguments() {
        let xml = toast_xml(&approval());
        assert_eq!(
            xml,
            concat!(
                r#"<toast launch="notification=task%201%2F%26x"><visual><binding template="ToastGeneric">"#,
                r#"<text>Approve &lt;b&gt;&quot;rm&quot;&lt;/b&gt; &amp; go</text><text>Perry wants to run it.</text>"#,
                r#"</binding></visual><actions>"#,
                r#"<action content="Approve" arguments="notification=task%201%2F%26x&amp;action=perry.background.approve" activationType="foreground"/>"#,
                r#"<action content="Deny" arguments="notification=task%201%2F%26x&amp;action=perry.background.deny" activationType="foreground"/>"#,
                r#"</actions></toast>"#
            )
        );
        assert!(!toast_xml(&Notification { actions: vec![], ..approval() }).contains("<actions>"));
    }

    #[test]
    fn activation_arguments_parse_back_and_foreign_ones_are_refused() {
        let clicked = activation_arguments("task 1/&x", None);
        assert_eq!(
            parse_activation(&clicked),
            Some(NotificationResponse { notification_id: "task 1/&x".into(), action_id: None })
        );
        let approved = activation_arguments("t", Some("perry.background.approve"));
        assert_eq!(
            parse_activation(&approved),
            Some(NotificationResponse { notification_id: "t".into(), action_id: Some("perry.background.approve".into()) })
        );
        for foreign in ["", "action=x", "notification=t&run=calc", "notification=%ZZ", "notification"] {
            assert_eq!(parse_activation(foreign), None, "{foreign}");
        }
    }
}

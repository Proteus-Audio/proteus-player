use iced::keyboard::{Key, Modifiers, key::Named};
use iced::window;

use crate::app::messages::Message;

pub(crate) fn handle_key_press(
    window_id: window::Id,
    key: Key,
    modifiers: Modifiers,
) -> Option<Message> {
    match key {
        Key::Named(Named::Space) => Some(Message::PlayPauseShortcut(window_id)),
        Key::Named(Named::ArrowRight) => Some(Message::SeekByShortcut {
            window_id,
            offset: 5.0,
        }),
        Key::Named(Named::ArrowLeft) => Some(Message::SeekByShortcut {
            window_id,
            offset: -5.0,
        }),
        Key::Character(value) if modifiers.command() => {
            let value = value.to_lowercase();
            match value.as_str() {
                "n" => Some(Message::NewWindowShortcut(window_id)),
                "o" => Some(Message::OpenShortcut(window_id)),
                "w" => Some(Message::CloseWindowShortcut(window_id)),
                "+" | "=" => Some(Message::ZoomInShortcut(window_id)),
                "-" => Some(Message::ZoomOutShortcut(window_id)),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn format_time(time: f64) -> String {
    let total_seconds = time.max(0.0).round() as i64;
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{minutes:02}:{seconds:02}")
}

#[cfg(test)]
mod tests {
    use super::format_time;

    #[test]
    fn format_time_carries_rounded_seconds_into_minutes() {
        assert_eq!(format_time(59.6), "01:00");
        assert_eq!(format_time(59.4), "00:59");
        assert_eq!(format_time(125.0), "02:05");
        assert_eq!(format_time(-3.0), "00:00");
    }
}

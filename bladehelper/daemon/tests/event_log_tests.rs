use bladehelper_daemon::event_log::{
    format_event_message, map_event_type, EVENT_TYPE_ERROR, EVENT_TYPE_INFORMATION,
    EVENT_TYPE_WARNING, MAX_EVENT_MESSAGE_CHARS,
};
use log::Level;

#[test]
fn test_map_event_type_levels() {
    assert_eq!(map_event_type(Level::Error), EVENT_TYPE_ERROR);
    assert_eq!(map_event_type(Level::Warn), EVENT_TYPE_WARNING);
    assert_eq!(map_event_type(Level::Info), EVENT_TYPE_INFORMATION);
    assert_eq!(map_event_type(Level::Debug), EVENT_TYPE_INFORMATION);
    assert_eq!(map_event_type(Level::Trace), EVENT_TYPE_INFORMATION);
}

#[test]
fn test_format_event_message_sanitizes_and_truncates() {
    assert_eq!(
        format_event_message("bladehelper_daemon", "started"),
        "[bladehelper_daemon] started"
    );
    assert_eq!(format_event_message("", "plain"), "plain");
    assert_eq!(format_event_message("mod", "a\0b"), "[mod] a b");

    let huge = "x".repeat(MAX_EVENT_MESSAGE_CHARS + 500);
    let formatted = format_event_message("t", &huge);
    assert_eq!(formatted.chars().count(), MAX_EVENT_MESSAGE_CHARS);
    assert!(formatted.ends_with("..."));
}

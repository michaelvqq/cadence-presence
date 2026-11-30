//! Install before any icon can emit: tray-icon's handler is a write-once cell.
pub(crate) fn discard_unused_events() {
    tray_icon::TrayIconEvent::set_event_handler(Some(|_| {}));
}

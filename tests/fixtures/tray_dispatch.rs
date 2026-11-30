use super::*;

#[test]
fn unused_native_dispatch_does_not_queue() {
    startup::discard_unused_events();
    for index in 0..100_000 {
        let id = TrayIconId::new("synthetic");
        let position = dpi::PhysicalPosition::default();
        let rect = Rect::default();
        let event = match index % 4 {
            0 => TrayIconEvent::Move { id, position, rect },
            1 => TrayIconEvent::Enter { id, position, rect },
            2 => TrayIconEvent::Leave { id, position, rect },
            _ => TrayIconEvent::Click {
                id,
                position,
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Down,
            },
        };
        // Actual crate-private entry point used by the pinned native backend.
        TrayIconEvent::send(event);
    }
    assert_eq!(TrayIconEvent::receiver().len(), 0);
    println!("native_dispatch=100000 default_receiver=0");
}

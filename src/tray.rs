//! Native handles are created, updated, and dropped exclusively on the main thread.
use crate::{
    app::{run_worker_with_cover, supervise_worker, Command, Status},
    config::Config,
    cover::CachedCover,
    model::PlayerPreference,
    platform::macos::{ItunesCover, MacMediaSource},
    presence::discord::DiscordTransport,
};
use std::{
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
use tao::{
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::macos::{ActivationPolicy, EventLoopExtMacOS},
};
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

enum UiEvent {
    Menu(MenuEvent),
    Status(Status),
    WorkerFailed(String),
}

struct NativeTray {
    icon: TrayIcon,
    status: MenuItem,
    sharing: CheckMenuItem,
    players: [CheckMenuItem; 3],
    quit: MenuItem,
    acknowledged: Status,
}

impl NativeTray {
    fn new(config: &Config) -> Result<Self, String> {
        let menu = Menu::new();
        let status = MenuItem::new("Starting…", false, None);
        let sharing = CheckMenuItem::new(
            "Share listening activity",
            true,
            config.sharing_enabled,
            None,
        );
        let players = [
            CheckMenuItem::new(
                "Automatic",
                true,
                config.player == PlayerPreference::Automatic,
                None,
            ),
            CheckMenuItem::new(
                "Apple Music",
                true,
                config.player == PlayerPreference::AppleMusic,
                None,
            ),
            CheckMenuItem::new(
                "Spotify",
                true,
                config.player == PlayerPreference::Spotify,
                None,
            ),
        ];
        let quit = MenuItem::new("Quit Cadence Presence", true, None);
        menu.append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &sharing,
            &players[0],
            &players[1],
            &players[2],
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .map_err(|error| error.to_string())?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(cadence_icon()?)
            .with_icon_as_template(true)
            .with_tooltip("Cadence Presence")
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            icon,
            status,
            sharing,
            players,
            quit,
            acknowledged: Status {
                sharing: config.sharing_enabled,
                player: config.player,
                active: false,
                message: "Starting…".into(),
                shutdown: false,
            },
        })
    }

    fn update(&mut self, status: Status) {
        self.status.set_text(&status.message);
        self.sharing.set_checked(status.sharing);
        for (item, player) in self.players.iter().zip([
            PlayerPreference::Automatic,
            PlayerPreference::AppleMusic,
            PlayerPreference::Spotify,
        ]) {
            item.set_checked(status.player == player);
        }
        self.icon
            .set_title(Some(if status.active { "•" } else { "" }));
        self.acknowledged = status;
    }

    fn command(&mut self, event: &MenuEvent) -> Option<Command> {
        let command = if event.id == *self.quit.id() {
            Some(Command::Quit)
        } else if event.id == *self.sharing.id() {
            Some(Command::SetSharing(!self.acknowledged.sharing))
        } else {
            self.players
                .iter()
                .position(|item| event.id == *item.id())
                .map(|index| {
                    Command::SetPlayer(
                        [
                            PlayerPreference::Automatic,
                            PlayerPreference::AppleMusic,
                            PlayerPreference::Spotify,
                        ][index],
                    )
                })
        };
        // Native checkbox items toggle optimistically. Restore acknowledged values
        // until the worker confirms persistence (or the privacy-only override).
        self.update(self.acknowledged.clone());
        command
    }

    fn set_controls_enabled(&self, enabled: bool) {
        self.sharing.set_enabled(enabled);
        for item in &self.players {
            item.set_enabled(enabled);
        }
        self.quit.set_enabled(enabled);
    }
}

/// Approved three-capsule mark, rendered once at 2x menu-bar resolution.
fn cadence_icon() -> Result<Icon, String> {
    Icon::from_rgba(
        crate::tray_pixels::rgba(),
        crate::tray_pixels::SIZE,
        crate::tray_pixels::SIZE,
    )
    .map_err(|error| error.to_string())
}

/// Must be called on the process main thread, after validating the configuration.
pub fn run(path: PathBuf, config: Config) -> Result<(), String> {
    crate::tray_events::discard_unused_events();
    let mut event_loop = EventLoopBuilder::<UiEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    let menu_proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = menu_proxy.send_event(UiEvent::Menu(event));
    }));
    let worker_proxy = event_loop.create_proxy();
    let (commands, receiver) = mpsc::channel();
    let mut startup = Some((path, config, receiver, worker_proxy));
    let mut tray: Option<NativeTray> = None;
    let mut deadline: Option<Instant> = None;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        match event {
            Event::NewEvents(StartCause::Init) => {
                // AppKit's event loop is initialized before any status item exists.
                let (path, config, receiver, proxy) = startup.take().expect("one initialization");
                match NativeTray::new(&config) {
                    Ok(native) => tray = Some(native),
                    Err(error) => {
                        eprintln!("Cadence Presence: could not create menu bar: {error}");
                        *control_flow = ControlFlow::Exit;
                        return;
                    }
                }
                if let Err(error) = std::thread::Builder::new()
                    .name("cadence-presence-worker".into())
                    .spawn(move || {
                        let updates = proxy.clone();
                        supervise_worker(
                            || {
                                run_worker_with_cover(
                                    path,
                                    config,
                                    receiver,
                                    move |status| {
                                        let _ = updates.send_event(UiEvent::Status(status));
                                    },
                                    MacMediaSource,
                                    DiscordTransport::new,
                                    Box::new(CachedCover::new(ItunesCover, 64)),
                                )
                            },
                            |error| {
                                let _ = proxy.send_event(UiEvent::WorkerFailed(error));
                            },
                        );
                    })
                {
                    eprintln!("Cadence Presence: could not start worker: {error}");
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(UiEvent::Menu(event)) if deadline.is_none() => {
                if let Some(native) = &mut tray {
                    if let Some(command) = native.command(&event) {
                        let quitting = matches!(command, Command::Quit);
                        if commands.send(command).is_err() {
                            eprintln!("Cadence Presence: worker unavailable");
                            *control_flow = ControlFlow::Exit;
                        } else if quitting {
                            native.set_controls_enabled(false);
                            native.status.set_text("Stopping; clearing activity…");
                            let until = Instant::now() + Duration::from_secs(8);
                            deadline = Some(until);
                            *control_flow = ControlFlow::WaitUntil(until);
                        }
                    }
                }
            }
            Event::UserEvent(UiEvent::Status(status)) => {
                if status.shutdown {
                    *control_flow = ControlFlow::Exit;
                }
                if let Some(native) = &mut tray {
                    native.update(status);
                }
            }
            Event::UserEvent(UiEvent::WorkerFailed(error)) => {
                eprintln!("Cadence Presence: worker stopped: {error}");
                *control_flow = ControlFlow::Exit;
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) if deadline.is_some() => {
                eprintln!("Cadence Presence: shutdown timed out; clear was not acknowledged");
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                // Covers native termination in addition to the explicit Quit action.
                let _ = commands.send(Command::Quit);
                tray.take();
            }
            _ => {}
        }
    });
}

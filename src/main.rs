use cadence_presence::config;
use std::path::PathBuf;

const HELP: &str = "\
Cadence Presence — macOS music-to-Discord presence

Usage: cadence-presence [--config PATH] [--check-config]
       cadence-presence --help

  --config PATH   Use an isolated configuration file
  --check-config  Validate configuration without GUI, players, or Discord
  --help          Show this help without reading configuration

Without a Discord application ID, the menu bar runs in detection-only mode.
";

fn start() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let mut path = None;
    let mut check = false;
    let mut help = false;
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            help = true;
        } else if arg == "--check-config" {
            check = true;
        } else if arg == "--config" && path.is_none() {
            let value = args.next().ok_or("--config requires PATH; use --help")?;
            if value.to_string_lossy().starts_with("--") {
                return Err("--config requires PATH; use --help".into());
            }
            path = Some(PathBuf::from(value));
        } else {
            return Err("Unknown or repeated argument; use --help".into());
        }
    }
    if help {
        print!("{HELP}");
        return Ok(());
    }
    let path = path
        .map(Ok)
        .unwrap_or_else(config::config_path)
        .map_err(|error| error.to_string())?;
    let config = config::load(&path).map_err(|error| error.to_string())?;
    if check {
        println!(
            "Configuration valid: {} ({})",
            path.display(),
            if config.discord_application_id.is_some() {
                "Discord application configured"
            } else {
                "detection only; Discord application ID required"
            }
        );
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        cadence_presence::tray::run(path, config)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("Unsupported platform: Cadence Presence requires macOS; no tray or media detector is available".into())
    }
}

fn main() {
    if let Err(error) = start() {
        eprintln!("Cadence Presence: {error}");
        std::process::exit(1);
    }
}

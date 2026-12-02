#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use berth::app::App;
use berth::core::Connector;
use berth::endpoint::{DiscoveryEnv, Endpoint, Source, discover};
use berth::engine::SharedEngine;
use berth::engine::docker::DockerEngine;
use berth::engine::fake::FakeEngine;
use berth::store::{self, Config};
use berth::worker::{Backend, Repaint};

const HELP: &str = "berth - a lightweight native Docker and Podman desktop GUI

USAGE:
  berth                       start the app and connect to the engine it finds
  berth --demo                run against built-in sample data (no engine needed)
  berth --measure [--demo] [--seconds N]
                              open an off-screen, never-activated window, run for N seconds
                              (default 8) and print the working set of the process
  berth --version

berth connects to an engine that is already running. It looks at the default pipe or
socket, DOCKER_HOST and your Docker contexts; more can be added in System.";

struct Shell {
    app: App,
    // Kept alive for the engine thread; dropped (and joined) with the window.
    _backend: Backend,
    measure: Option<Measure>,
}

struct Measure {
    started: Instant,
    seconds: f64,
    /// The result is printed once; the window needs a few more frames to close.
    reported: bool,
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.frame(ui);
        if let Some(m) = &mut self.measure {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            if !m.reported && m.started.elapsed().as_secs_f64() >= m.seconds {
                m.reported = true;
                let ws = berth::sysinfo::working_set_bytes();
                let shown = self.app.core.containers.len();
                match ws {
                    Some(b) => println!(
                        "berth working set {:.1} MB after {:.0} s ({} containers shown, connected: {})",
                        b as f64 / 1_048_576.0,
                        m.started.elapsed().as_secs_f64(),
                        shown,
                        self.app.core.is_connected()
                    ),
                    None => println!("working set is not available on this platform"),
                }
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_console();
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("berth=info,warn"))
        .format_timestamp_millis()
        .init();
    let demo = args.iter().any(|a| a == "--demo");
    let result = match args.first().map(String::as_str) {
        None => run(false, None),
        Some("--version" | "-V") => {
            println!("berth {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        Some("--demo") if args.len() == 1 => run(true, None),
        Some("--measure") => {
            let seconds = args
                .iter()
                .position(|a| a == "--seconds")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(8.0);
            run(demo, Some(seconds))
        }
        Some(other) => Err(anyhow!("unknown argument {other}\n\n{HELP}")),
    };
    if let Err(e) = result {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

/// Release builds use the Windows GUI subsystem (no console window). When started from a
/// terminal with CLI arguments, attach to that terminal so output is visible.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn run(demo: bool, measure: Option<f64>) -> Result<()> {
    let backend = Backend::start()?;
    let handle = backend.handle();

    // A demo or measure run never touches the user's config file.
    let isolated = demo || measure.is_some();
    let cfg_path = if isolated { None } else { store::config_path() };
    let cfg: Config = cfg_path
        .as_deref()
        .map(store::load_from)
        .unwrap_or_default();

    let (connector, discovered): (Connector, Vec<Endpoint>) = if demo {
        let engine: SharedEngine = Arc::new(FakeEngine::demo());
        (
            Arc::new(move |_| Ok(engine.clone())),
            vec![Endpoint::new(
                "Demo engine",
                "unix:///demo.sock",
                Source::Default,
            )],
        )
    } else {
        (
            Arc::new(|ep: &Endpoint| {
                DockerEngine::connect(ep).map(|e| Arc::new(e) as SharedEngine)
            }),
            discover(&DiscoveryEnv::current()),
        )
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("berth")
        .with_app_id("berth")
        .with_icon(Arc::new(berth::icon::window_icon()))
        .with_inner_size([1180.0, 740.0])
        .with_min_inner_size([760.0, 480.0]);
    if measure.is_some() {
        // Placed far off-screen and never activated: it cannot take focus from other work.
        viewport = viewport
            .with_position([-6000.0, -6000.0])
            .with_active(false)
            .with_taskbar(false);
    }
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "berth",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let repaint: Repaint = Arc::new(move || ctx.request_repaint());
            let mut app = App::new(repaint, handle, connector, cfg, cfg_path, Vec::new());
            let all = app.all_endpoints(&discovered);
            app.core.set_endpoints(all);
            Ok(Box::new(Shell {
                app,
                _backend: backend,
                measure: measure.map(|seconds| Measure {
                    started: Instant::now(),
                    seconds,
                    reported: false,
                }),
            }))
        }),
    )
    .map_err(|e| anyhow!("{e}"))
}

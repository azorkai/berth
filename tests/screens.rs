//! Headless UI rendering with egui_kittest (wgpu, no window) on the fake engine.
//!
//! The tests drive the real `App` against `FakeEngine` sample data, check state and write the
//! PNGs in `docs/screens` when `BERTH_WRITE_SCREENS` is set:
//! `BERTH_WRITE_SCREENS=1 cargo test --test screens`

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use berth::app::App;
use berth::endpoint::{Endpoint, Source};
use berth::engine::SharedEngine;
use berth::engine::fake::FakeEngine;
use berth::store::{Config, ThemeChoice};
use berth::ui::detail::DetailUi;
use berth::ui::{DetailTab, Page};
use berth::worker::Backend;
use egui_kittest::Harness;

const SIZE: [f32; 2] = [1180.0, 740.0];

/// GPU-backed harnesses run one at a time: two wgpu devices created and torn down on parallel
/// test threads can crash the process on Windows (D3D12).
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

struct Rig {
    h: Harness<'static, Option<App>>,
    engine: Arc<FakeEngine>,
    // Dropped after the harness (and the app inside it).
    _backend: Backend,
}

fn rig(engine: FakeEngine, theme: ThemeChoice) -> Rig {
    let h: Harness<'static, Option<App>> = Harness::builder()
        .with_size(SIZE)
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut Option<App>| {
                if let Some(a) = app {
                    a.frame(ui);
                }
            },
            None,
        );
    let backend = Backend::start().expect("engine thread");
    let engine = Arc::new(engine);
    let e: SharedEngine = engine.clone();
    let ctx = h.ctx.clone();
    let mut cfg = Config::default();
    cfg.settings.theme = theme;
    let mut rig = Rig {
        h,
        engine,
        _backend: backend,
    };
    let app = App::new(
        Arc::new(move || ctx.request_repaint()),
        rig._backend.handle(),
        Arc::new(move |_| Ok(e.clone())),
        cfg,
        None,
        vec![Endpoint::new(
            "Local engine",
            "unix:///var/run/docker.sock",
            Source::Default,
        )],
    );
    *rig.h.state_mut() = Some(app);
    rig
}

impl Rig {
    fn app(&self) -> &App {
        self.h.state().as_ref().expect("app")
    }

    fn app_mut(&mut self) -> &mut App {
        self.h.state_mut().as_mut().expect("app")
    }

    /// Runs frames until `cond` holds (the engine answers on another thread).
    fn until(&mut self, what: &str, mut cond: impl FnMut(&App) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.h.step();
            if cond(self.app()) {
                return;
            }
            assert!(Instant::now() < end, "timed out waiting for: {what}");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn connected(&mut self) {
        self.until("connection and first lists", |a| {
            a.core.is_connected() && a.core.containers_loaded
        });
    }

    fn settle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.h.step();
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn open(&mut self, id_prefix: &str, tab: DetailTab) {
        let id = self
            .app()
            .core
            .containers
            .iter()
            .find(|c| c.id.starts_with(id_prefix))
            .map(|c| c.id.clone())
            .expect("container exists");
        let app = self.app_mut();
        app.page = Page::Containers;
        app.detail = Some(DetailUi::new(&id, tab, false));
    }
}

fn out_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("screens")
}

fn save(h: &mut Harness<'_, Option<App>>, name: &str) -> image::RgbaImage {
    let mut img = None;
    for attempt in 0..6 {
        match h.render() {
            Ok(i) => {
                img = Some(i);
                break;
            }
            Err(e) => {
                eprintln!("render attempt {attempt} failed: {e}");
                std::thread::sleep(Duration::from_millis(500));
                h.step();
            }
        }
    }
    let mut img = img.expect("render failed repeatedly");
    // The harness draws the UI inside an 8 px frame; crop it so the PNG matches the window.
    let (w, hh) = img.dimensions();
    if w > 16 && hh > 16 {
        img = image::imageops::crop_imm(&img, 8, 8, w - 16, hh - 16).to_image();
    }
    if std::env::var_os("BERTH_WRITE_SCREENS").is_some() {
        let p = out_dir().join(name);
        std::fs::create_dir_all(out_dir()).ok();
        img.save(&p).expect("save png");
        println!("wrote {}", p.display());
    }
    img
}

/// Not a blank frame: there are many distinct colors.
fn assert_has_content(img: &image::RgbaImage) {
    let mut seen = std::collections::HashSet::new();
    for p in img.pixels().step_by(97) {
        seen.insert(p.0);
    }
    assert!(seen.len() > 20, "frame looks blank ({} colors)", seen.len());
}

fn demo() -> FakeEngine {
    FakeEngine::demo().with_tick(Duration::from_millis(150))
}

#[test]
fn containers_list_grouped_by_compose_project() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Dark);
    r.connected();
    r.app_mut().page = Page::Containers;
    // Let a few stats samples arrive so CPU and memory columns have values.
    r.until("stats for running containers", |a| {
        a.core.usage_totals().1 > 0
    });
    r.settle(6);
    assert_eq!(r.app().core.containers.len(), 8);
    assert_eq!(r.app().core.counts().running, 5);
    let img = save(&mut r.h, "containers.png");
    assert_has_content(&img);
}

#[test]
fn logs_follow_and_render() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Dark);
    r.connected();
    r.open("b2c3", DetailTab::Logs);
    r.until("log lines", |a| {
        a.core
            .logs
            .values()
            .any(|l| l.shared.lock().map(|s| s.buf.len() > 5).unwrap_or(false))
    });
    r.settle(4);
    let img = save(&mut r.h, "logs.png");
    assert_has_content(&img);
}

#[test]
fn terminal_runs_commands() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Dark);
    r.connected();
    r.open("e5f6", DetailTab::Terminal);
    r.until("shell prompt", |a| {
        a.core.terms.values().any(|t| {
            t.shared
                .lock()
                .map(|s| s.parser.screen().contents().contains("root@host"))
                .unwrap_or(false)
        })
    });
    let id = r.app().detail.as_ref().expect("detail").id.clone();
    for cmd in ["uname -a\r", "ls\r", "echo berth works\r"] {
        r.app()
            .core
            .terms
            .get(&id)
            .expect("terminal")
            .send(cmd.as_bytes().to_vec());
        r.settle(3);
    }
    r.until("command output", |a| {
        a.core.terms.values().any(|t| {
            t.shared
                .lock()
                .map(|s| s.parser.screen().contents().contains("berth works"))
                .unwrap_or(false)
        })
    });
    // The grid follows the window size and was reported to the engine.
    let (cols, rows) = r.app().core.terms.get(&id).expect("terminal").size();
    assert!(cols >= 80 && rows >= 20, "terminal size {cols}x{rows}");
    r.settle(3);
    let img = save(&mut r.h, "terminal.png");
    assert_has_content(&img);
}

#[test]
fn images_page_lists_usage() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Dark);
    r.connected();
    r.app_mut().page = Page::Images;
    r.until("images", |a| a.core.images_loaded);
    r.settle(4);
    assert_eq!(r.app().core.images.len(), 9);
    let img = save(&mut r.h, "images.png");
    assert_has_content(&img);
}

#[test]
fn home_and_overview_charts() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Dark);
    r.connected();
    r.until("several stats samples", |a| {
        a.core
            .stats
            .lock()
            .map(|s| s.values().any(|h| h.cpu.points.len() >= 8))
            .unwrap_or(false)
    });
    r.settle(3);
    let img = save(&mut r.h, "home.png");
    assert_has_content(&img);
    r.open("b2c3", DetailTab::Overview);
    r.until("inspect document", |a| {
        a.core.inspect.values().any(|v| v.is_ok())
    });
    r.settle(4);
    let img = save(&mut r.h, "overview.png");
    assert_has_content(&img);
}

#[test]
fn system_page_and_light_theme() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Light);
    r.connected();
    r.app_mut().page = Page::System;
    r.until("disk usage", |a| a.core.disk.is_some());
    r.settle(4);
    let img = save(&mut r.h, "system-light.png");
    assert_has_content(&img);
}

#[test]
fn engine_down_shows_the_offline_screen_and_recovers() {
    let _g = gpu_lock();
    let engine = demo();
    engine.set_online(false);
    let mut r = rig(engine, ThemeChoice::Dark);
    r.until("down state", |a| {
        matches!(a.core.conn, berth::core::Conn::Down { .. })
    });
    r.settle(3);
    let img = save(&mut r.h, "offline.png");
    assert_has_content(&img);
    // Start the engine: berth reconnects by itself.
    r.engine.set_online(true);
    r.until("reconnect", |a| {
        a.core.is_connected() && a.core.containers_loaded
    });
}

#[test]
fn keyboard_shortcuts_switch_pages() {
    let _g = gpu_lock();
    let mut r = rig(demo(), ThemeChoice::Dark);
    r.connected();
    r.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num3);
    r.settle(2);
    assert_eq!(r.app().page, Page::Images);
    r.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    r.settle(2);
    assert_eq!(r.app().page, Page::Containers);
    r.h.key_press(egui::Key::F1);
    r.settle(2);
    assert!(r.app().help);
}

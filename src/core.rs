//! Application state without any UI: which engine is connected, the lists, live stats, running
//! operations. The UI reads it and calls its methods; everything slow runs on the backend
//! runtime and reports back through a channel that [`Core::poll`] drains each frame.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use tokio::runtime::Handle;
use tokio::task::AbortHandle;

use crate::endpoint::Endpoint;
use crate::engine::{EngineError, SharedEngine};
use crate::model::*;
use crate::pull::PullState;
use crate::session::LogSession;
use crate::stats::StatsHistory;
use crate::term::{self, TermSession};
use crate::worker::Repaint;

pub type Connector = Arc<dyn Fn(&Endpoint) -> Result<SharedEngine, EngineError> + Send + Sync>;
pub type StatsStore = Arc<Mutex<HashMap<String, StatsHistory>>>;

const PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Streams for more containers than this are not opened (the list still works).
const MAX_STATS_STREAMS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conn {
    /// Nothing selected yet / looking for an engine.
    Searching,
    Connecting,
    Connected,
    /// Not reachable; retried until it is.
    Down {
        error: String,
        retry_at: Instant,
        attempts: u32,
    },
}

pub enum Event {
    /// Result of probing every known endpoint. `alive[i]` is the info of `endpoints[i]` if it answered.
    Probe {
        epoch: u64,
        results: Vec<(String, Result<EngineInfo, EngineError>)>,
    },
    Info {
        epoch: u64,
        result: Result<EngineInfo, EngineError>,
    },
    Containers {
        epoch: u64,
        result: Result<Vec<Container>, EngineError>,
    },
    Images {
        epoch: u64,
        result: Result<Vec<Image>, EngineError>,
    },
    Volumes {
        epoch: u64,
        result: Result<Vec<Volume>, EngineError>,
    },
    Networks {
        epoch: u64,
        result: Result<Vec<Network>, EngineError>,
    },
    Disk {
        epoch: u64,
        result: Result<DiskUsage, EngineError>,
    },
    Inspect {
        epoch: u64,
        id: String,
        result: Result<serde_json::Value, EngineError>,
    },
    Op {
        epoch: u64,
        label: String,
        result: Result<String, EngineError>,
    },
    StatsEnded {
        epoch: u64,
        id: String,
    },
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

/// Which lists the visible page needs refreshed regularly.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wants {
    pub images: bool,
    pub volumes: bool,
    pub networks: bool,
    pub info: bool,
}

#[derive(Default)]
struct Timers {
    containers: Option<Instant>,
    images: Option<Instant>,
    volumes: Option<Instant>,
    networks: Option<Instant>,
    info: Option<Instant>,
}

pub struct Core {
    handle: Handle,
    repaint: Repaint,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    connector: Connector,
    started: Instant,

    pub endpoints: Vec<Endpoint>,
    /// Index into `endpoints` of the selected engine.
    pub active: Option<usize>,
    /// `host` -> answered the last probe.
    pub reachable: HashMap<String, bool>,
    engine: Option<SharedEngine>,
    epoch: u64,
    pub conn: Conn,
    /// Set once something was loaded from an engine: the UI then keeps showing stale data
    /// under a "reconnecting" banner instead of the full "not running" screen.
    pub ever_connected: bool,
    pub last_error: Option<String>,

    pub info: Option<EngineInfo>,
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    pub volumes: Vec<Volume>,
    pub networks: Vec<Network>,
    pub disk: Option<DiskUsage>,
    pub containers_loaded: bool,
    pub images_loaded: bool,
    pub volumes_loaded: bool,
    pub networks_loaded: bool,

    pub stats: StatsStore,
    stats_tasks: HashMap<String, AbortHandle>,
    pub inspect: HashMap<String, Result<serde_json::Value, String>>,
    inspect_pending: HashSet<String>,

    pub logs: HashMap<String, LogSession>,
    pub terms: HashMap<String, TermSession>,
    pub pulls: Vec<Arc<Mutex<PullState>>>,
    pub toasts: Vec<Toast>,
    /// Operations in flight (shown as a spinner in the status bar).
    pub busy: usize,
    in_flight: HashSet<&'static str>,
    timers: Timers,
    probing: bool,
    pub refresh_every: Duration,
}

impl Core {
    pub fn new(handle: Handle, repaint: Repaint, connector: Connector) -> Self {
        let (tx, rx) = channel();
        Self {
            handle,
            repaint,
            tx,
            rx,
            connector,
            started: Instant::now(),
            endpoints: Vec::new(),
            active: None,
            reachable: HashMap::new(),
            engine: None,
            epoch: 0,
            conn: Conn::Searching,
            ever_connected: false,
            last_error: None,
            info: None,
            containers: Vec::new(),
            images: Vec::new(),
            volumes: Vec::new(),
            networks: Vec::new(),
            disk: None,
            containers_loaded: false,
            images_loaded: false,
            volumes_loaded: false,
            networks_loaded: false,
            stats: Arc::new(Mutex::new(HashMap::new())),
            stats_tasks: HashMap::new(),
            inspect: HashMap::new(),
            inspect_pending: HashSet::new(),
            logs: HashMap::new(),
            terms: HashMap::new(),
            pulls: Vec::new(),
            toasts: Vec::new(),
            busy: 0,
            in_flight: HashSet::new(),
            timers: Timers::default(),
            probing: false,
            refresh_every: Duration::from_secs(2),
        }
    }

    pub fn handle(&self) -> &Handle {
        &self.handle
    }

    pub fn engine(&self) -> Option<SharedEngine> {
        self.engine.clone()
    }

    pub fn repaint_fn(&self) -> Repaint {
        self.repaint.clone()
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.conn, Conn::Connected)
    }

    pub fn active_endpoint(&self) -> Option<&Endpoint> {
        self.active.and_then(|i| self.endpoints.get(i))
    }

    pub fn os_type(&self) -> &str {
        self.info.as_ref().map_or("linux", |i| i.os_type.as_str())
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push(Toast {
            text: text.into(),
            error,
            at: Instant::now(),
        });
        if self.toasts.len() > 6 {
            self.toasts.remove(0);
        }
        (self.repaint)();
    }

    fn send_from(tx: &Sender<Event>, repaint: &Repaint, e: Event) {
        let _ = tx.send(e);
        repaint();
    }

    // ---- endpoints and connection -------------------------------------------------------

    /// Replaces the endpoint list (keeping the selection by `host`).
    pub fn set_endpoints(&mut self, eps: Vec<Endpoint>) {
        let cur = self.active_endpoint().map(|e| e.host.clone());
        self.endpoints = eps;
        self.active = cur.and_then(|h| self.endpoints.iter().position(|e| e.host == h));
    }

    /// Looks for a running engine among all endpoints and connects to the preferred one
    /// (`prefer` = the last one that worked). Keeps looking while none answers.
    pub fn start_probe(&mut self, prefer: Option<&str>) {
        if self.probing || self.endpoints.is_empty() {
            return;
        }
        self.probing = true;
        if let Some(p) = prefer
            && self.active.is_none()
        {
            self.active = self.endpoints.iter().position(|e| e.host == p);
        }
        let eps = self.endpoints.clone();
        let connector = self.connector.clone();
        let (tx, repaint, epoch) = (self.tx.clone(), self.repaint.clone(), self.epoch);
        self.handle.spawn(async move {
            let futs = eps.iter().map(|ep| {
                let connector = connector.clone();
                let ep = ep.clone();
                async move {
                    let r = match connector(&ep) {
                        Ok(engine) => {
                            match tokio::time::timeout(PROBE_TIMEOUT, engine.info()).await {
                                Ok(r) => r,
                                Err(_) => Err(EngineError::Unreachable("timed out".into())),
                            }
                        }
                        Err(e) => Err(e),
                    };
                    (ep.host.clone(), r)
                }
            });
            let results = futures_util::future::join_all(futs).await;
            Self::send_from(&tx, &repaint, Event::Probe { epoch, results });
        });
    }

    /// Connects to `endpoints[index]` and starts loading.
    pub fn select(&mut self, index: usize) {
        let Some(ep) = self.endpoints.get(index).cloned() else {
            return;
        };
        self.reset_state();
        self.active = Some(index);
        self.conn = Conn::Connecting;
        match (self.connector)(&ep) {
            Ok(engine) => {
                self.engine = Some(engine.clone());
                let (tx, repaint, epoch) = (self.tx.clone(), self.repaint.clone(), self.epoch);
                self.handle.spawn(async move {
                    let result = match tokio::time::timeout(PROBE_TIMEOUT * 2, engine.info()).await
                    {
                        Ok(r) => r,
                        Err(_) => Err(EngineError::Unreachable(
                            "the engine did not answer in time".into(),
                        )),
                    };
                    Self::send_from(&tx, &repaint, Event::Info { epoch, result });
                });
            }
            Err(e) => self.go_down(e.to_string(), 0),
        }
    }

    /// Drops everything tied to the previous engine; late events of it are ignored via `epoch`.
    fn reset_state(&mut self) {
        self.epoch += 1;
        self.engine = None;
        for (_, h) in self.stats_tasks.drain() {
            h.abort();
        }
        self.stats.lock().unwrap().clear();
        self.logs.clear();
        self.terms.clear();
        self.pulls.clear();
        self.info = None;
        self.containers.clear();
        self.images.clear();
        self.volumes.clear();
        self.networks.clear();
        self.disk = None;
        self.containers_loaded = false;
        self.images_loaded = false;
        self.volumes_loaded = false;
        self.networks_loaded = false;
        self.inspect.clear();
        self.inspect_pending.clear();
        self.in_flight.clear();
        self.timers = Timers::default();
        self.ever_connected = false;
        self.busy = 0;
    }

    fn go_down(&mut self, error: String, attempts: u32) {
        let wait = Duration::from_secs((2 + attempts as u64 * 2).min(10));
        self.last_error = Some(error.clone());
        self.conn = Conn::Down {
            error,
            retry_at: Instant::now() + wait,
            attempts: attempts + 1,
        };
        // The engine handle stays: a pipe/socket reconnects per request.
        for (_, h) in self.stats_tasks.drain() {
            h.abort();
        }
        (self.repaint)();
    }

    /// Seconds until the next automatic retry, if the engine is down.
    pub fn retry_in(&self) -> Option<u64> {
        match &self.conn {
            Conn::Down { retry_at, .. } => {
                Some(retry_at.saturating_duration_since(Instant::now()).as_secs() + 1)
            }
            _ => None,
        }
    }

    // ---- per-frame driver -----------------------------------------------------------------

    /// Applies finished background work. Call once per frame.
    pub fn poll(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            self.handle_event(ev);
        }
        self.toasts
            .retain(|t| t.at.elapsed() < Duration::from_secs(if t.error { 12 } else { 5 }));
    }

    /// Starts periodic refreshes and reconnect attempts. Call once per frame after `poll`.
    pub fn tick(&mut self, wants: Wants) {
        let now = Instant::now();
        match self.conn.clone() {
            Conn::Searching => {
                if self.active.is_none() {
                    self.start_probe(None);
                }
            }
            Conn::Down { retry_at, .. } => {
                if now >= retry_at {
                    // While down, look at every endpoint: the engine may have come up elsewhere.
                    self.start_probe(None);
                }
            }
            Conn::Connecting => {}
            Conn::Connected => {
                let every = self.refresh_every;
                if self.due(self.timers.containers, every) {
                    self.timers.containers = Some(now);
                    self.fetch_containers();
                }
                let slow = Duration::from_secs(3);
                if wants.images && self.due(self.timers.images, slow) {
                    self.timers.images = Some(now);
                    self.fetch_images();
                }
                if wants.volumes && self.due(self.timers.volumes, slow) {
                    self.timers.volumes = Some(now);
                    self.fetch_volumes();
                }
                if wants.networks && self.due(self.timers.networks, slow) {
                    self.timers.networks = Some(now);
                    self.fetch_networks();
                }
                if wants.info && self.due(self.timers.info, Duration::from_secs(5)) {
                    self.timers.info = Some(now);
                    self.fetch_info();
                }
            }
        }
    }

    /// Next moment something needs doing, for `request_repaint_after`.
    pub fn next_wake(&self) -> Duration {
        match &self.conn {
            Conn::Connected => self.refresh_every,
            Conn::Down { retry_at, .. } => retry_at
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(250))
                .min(Duration::from_secs(1)),
            _ => Duration::from_millis(250),
        }
    }

    fn due(&self, last: Option<Instant>, every: Duration) -> bool {
        last.is_none_or(|t| t.elapsed() >= every)
    }

    /// Reload everything shortly (after an operation).
    pub fn refresh_soon(&mut self) {
        self.timers = Timers::default();
        (self.repaint)();
    }

    // ---- fetchers -------------------------------------------------------------------------

    fn call<T, F, Fut>(
        &mut self,
        key: &'static str,
        f: F,
        wrap: fn(u64, Result<T, EngineError>) -> Event,
    ) where
        T: Send + 'static,
        F: FnOnce(SharedEngine) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, EngineError>> + Send + 'static,
    {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if !self.in_flight.insert(key) {
            return;
        }
        let (tx, repaint, epoch) = (self.tx.clone(), self.repaint.clone(), self.epoch);
        self.handle.spawn(async move {
            let result = match tokio::time::timeout(CALL_TIMEOUT, f(engine)).await {
                Ok(r) => r,
                Err(_) => Err(EngineError::Unreachable(
                    "the engine did not answer in time".into(),
                )),
            };
            Self::send_from(&tx, &repaint, wrap(epoch, result));
        });
    }

    pub fn fetch_info(&mut self) {
        self.call(
            "info",
            |e| async move { e.info().await },
            |epoch, result| Event::Info { epoch, result },
        );
    }
    pub fn fetch_containers(&mut self) {
        self.call(
            "containers",
            |e| async move { e.list_containers().await },
            |epoch, result| Event::Containers { epoch, result },
        );
    }
    pub fn fetch_images(&mut self) {
        self.call(
            "images",
            |e| async move { e.list_images().await },
            |epoch, result| Event::Images { epoch, result },
        );
    }
    pub fn fetch_volumes(&mut self) {
        self.call(
            "volumes",
            |e| async move { e.list_volumes().await },
            |epoch, result| Event::Volumes { epoch, result },
        );
    }
    pub fn fetch_networks(&mut self) {
        self.call(
            "networks",
            |e| async move { e.list_networks().await },
            |epoch, result| Event::Networks { epoch, result },
        );
    }
    pub fn fetch_disk(&mut self) {
        self.call(
            "disk",
            |e| async move { e.disk_usage().await },
            |epoch, result| Event::Disk { epoch, result },
        );
    }

    pub fn fetch_inspect(&mut self, id: &str) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        if !self.inspect_pending.insert(id.to_string()) {
            return;
        }
        let (tx, repaint, epoch, id) = (
            self.tx.clone(),
            self.repaint.clone(),
            self.epoch,
            id.to_string(),
        );
        self.handle.spawn(async move {
            let result = engine.inspect_container(&id).await;
            Self::send_from(&tx, &repaint, Event::Inspect { epoch, id, result });
        });
    }

    pub fn load_all(&mut self) {
        self.fetch_containers();
        self.fetch_images();
        self.fetch_volumes();
        self.fetch_networks();
        self.fetch_disk();
    }

    // ---- operations ------------------------------------------------------------------------

    /// Runs one operation in the background and reports it with a toast; lists reload after.
    pub fn op<F, Fut>(&mut self, label: &str, f: F)
    where
        F: FnOnce(SharedEngine) -> Fut + Send + 'static,
        Fut: Future<Output = Result<String, EngineError>> + Send + 'static,
    {
        let Some(engine) = self.engine.clone() else {
            self.toast("Not connected to an engine", true);
            return;
        };
        self.busy += 1;
        let (tx, repaint, epoch, label) = (
            self.tx.clone(),
            self.repaint.clone(),
            self.epoch,
            label.to_string(),
        );
        self.handle.spawn(async move {
            let result = f(engine).await;
            Self::send_from(
                &tx,
                &repaint,
                Event::Op {
                    epoch,
                    label,
                    result,
                },
            );
        });
    }

    /// One action on several containers, one after the other. Reports how many worked and the
    /// first error.
    pub fn container_action(&mut self, ids: Vec<String>, action: ContainerAction) {
        if ids.is_empty() {
            return;
        }
        let names: Vec<String> = ids
            .iter()
            .map(|id| {
                self.containers.iter().find(|c| &c.id == id).map_or_else(
                    || crate::model::short_id(id).to_string(),
                    |c| c.name.clone(),
                )
            })
            .collect();
        let verb = action.verb();
        let label = if ids.len() == 1 {
            format!("{verb} {}", names[0])
        } else {
            format!("{verb} {} containers", ids.len())
        };
        if let ContainerAction::Remove { .. } = action {
            for id in &ids {
                self.logs.remove(id);
                self.terms.remove(id);
            }
        }
        self.op(&label.clone(), move |engine| async move {
            let mut done = 0;
            let mut first_err: Option<String> = None;
            for (id, name) in ids.iter().zip(names.iter()) {
                match engine.container_action(id, action).await {
                    Ok(()) => done += 1,
                    Err(e) => {
                        if e.is_connection() {
                            return Err(e);
                        }
                        first_err.get_or_insert(format!("{name}: {e}"));
                    }
                }
            }
            match first_err {
                None => Ok(past_tense(&label, done)),
                Some(e) => Err(EngineError::Other(if done > 0 {
                    format!("{done} done, then failed: {e}")
                } else {
                    e
                })),
            }
        });
    }

    pub fn prune(&mut self, kind: PruneKind) {
        let label = match kind {
            PruneKind::Containers => "prune containers",
            PruneKind::Images { all: false } => "prune dangling images",
            PruneKind::Images { all: true } => "prune unused images",
            PruneKind::Volumes => "prune volumes",
            PruneKind::Networks => "prune networks",
            PruneKind::BuildCache => "prune build cache",
        };
        self.op(label, move |e| async move {
            let r = e.prune(kind).await?;
            Ok(format!(
                "Removed {} item(s), reclaimed {}",
                r.deleted,
                crate::format::bytes_si(r.space_reclaimed)
            ))
        });
    }

    pub fn remove_image(&mut self, id: String, force: bool) {
        self.op("remove image", move |e| async move {
            e.remove_image(&id, force).await?;
            Ok("Image removed".to_string())
        });
    }

    pub fn create_volume(&mut self, name: String) {
        self.op("create volume", move |e| async move {
            e.create_volume(&name).await?;
            Ok(format!("Volume {name} created"))
        });
    }

    pub fn remove_volume(&mut self, name: String, force: bool) {
        self.op("remove volume", move |e| async move {
            e.remove_volume(&name, force).await?;
            Ok(format!("Volume {name} removed"))
        });
    }

    pub fn create_network(&mut self, name: String, driver: String) {
        self.op("create network", move |e| async move {
            e.create_network(&name, &driver).await?;
            Ok(format!("Network {name} created"))
        });
    }

    pub fn remove_network(&mut self, id: String, name: String) {
        self.op("remove network", move |e| async move {
            e.remove_network(&id).await?;
            Ok(format!("Network {name} removed"))
        });
    }

    /// Starts pulling an image; progress is read from the returned shared state.
    pub fn pull(&mut self, reference: &str) {
        let reference = reference.trim().to_string();
        if reference.is_empty() {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            self.toast("Not connected to an engine", true);
            return;
        };
        let state = Arc::new(Mutex::new(PullState::new(&reference)));
        self.pulls.push(state.clone());
        let (tx, repaint, epoch) = (self.tx.clone(), self.repaint.clone(), self.epoch);
        self.handle.spawn(async move {
            let mut stream = engine.pull_image(&reference);
            while let Some(item) = stream.next().await {
                match item {
                    Ok(ev) => {
                        if let Ok(mut s) = state.lock() {
                            s.apply(&ev);
                        }
                    }
                    Err(e) => {
                        if let Ok(mut s) = state.lock() {
                            s.error = Some(e.to_string());
                        }
                        break;
                    }
                }
                repaint();
            }
            let ok = state.lock().map(|mut s| {
                s.finish();
                s.error.is_none()
            });
            let label = format!("pull {reference}");
            let result = match (ok, state.lock().ok().and_then(|s| s.error.clone())) {
                (Ok(true), _) => Ok(format!("Pulled {reference}")),
                (_, Some(e)) => Err(EngineError::Other(e)),
                _ => Err(EngineError::Other("pull failed".into())),
            };
            Self::send_from(
                &tx,
                &repaint,
                Event::Op {
                    epoch,
                    label,
                    result,
                },
            );
        });
    }

    pub fn dismiss_finished_pulls(&mut self) {
        self.pulls
            .retain(|p| p.lock().map(|s| s.is_active()).unwrap_or(false));
    }

    // ---- sessions ---------------------------------------------------------------------------

    pub fn start_logs(&mut self, id: &str, opts: LogOptions, max_lines: usize) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let s = LogSession::start(
            &self.handle,
            engine,
            id,
            opts,
            max_lines,
            self.repaint.clone(),
        );
        self.logs.insert(id.to_string(), s);
    }

    pub fn start_terminal(&mut self, id: &str, cols: u16, rows: u16) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let cmd = term::shell_command(self.os_type());
        let s = TermSession::start(
            &self.handle,
            engine,
            id,
            cmd,
            cols,
            rows,
            self.repaint.clone(),
        );
        self.terms.insert(id.to_string(), s);
    }

    // ---- events -----------------------------------------------------------------------------

    fn handle_event(&mut self, ev: Event) {
        match ev {
            Event::Probe { epoch, results } => {
                self.probing = false;
                if epoch != self.epoch {
                    return;
                }
                for (host, r) in &results {
                    self.reachable.insert(host.clone(), r.is_ok());
                }
                if self.is_connected() || matches!(self.conn, Conn::Connecting) {
                    return;
                }
                // Preferred: the selected endpoint if it answers, else the first that does.
                let alive = |host: &str| results.iter().any(|(h, r)| h == host && r.is_ok());
                let pick = self
                    .active_endpoint()
                    .filter(|e| alive(&e.host))
                    .map(|e| e.host.clone())
                    .or_else(|| {
                        self.endpoints
                            .iter()
                            .find(|e| alive(&e.host))
                            .map(|e| e.host.clone())
                    });
                match pick.and_then(|h| self.endpoints.iter().position(|e| e.host == h)) {
                    Some(i) => self.select(i),
                    None => {
                        if self.active.is_none() {
                            self.active = if self.endpoints.is_empty() {
                                None
                            } else {
                                Some(0)
                            };
                        }
                        let err = results
                            .iter()
                            .find(|(h, _)| {
                                Some(h.as_str()) == self.active_endpoint().map(|e| e.host.as_str())
                            })
                            .and_then(|(_, r)| r.as_ref().err())
                            .map(|e| e.to_string())
                            .unwrap_or_else(|| "no engine found".to_string());
                        let attempts = match &self.conn {
                            Conn::Down { attempts, .. } => *attempts,
                            _ => 0,
                        };
                        self.go_down(err, attempts);
                    }
                }
            }
            Event::Info { epoch, result } => {
                self.in_flight.remove("info");
                if epoch != self.epoch {
                    return;
                }
                match result {
                    Ok(info) => {
                        let was_connected = self.is_connected();
                        self.info = Some(info);
                        self.last_error = None;
                        if !was_connected {
                            self.conn = Conn::Connected;
                            self.ever_connected = true;
                            self.timers = Timers::default();
                            self.load_all();
                        }
                    }
                    Err(e) => self.on_error(e),
                }
            }
            Event::Containers { epoch, result } => {
                self.in_flight.remove("containers");
                if epoch != self.epoch {
                    return;
                }
                match result {
                    Ok(list) => {
                        self.containers = list;
                        self.containers_loaded = true;
                        self.sync_stats();
                    }
                    Err(e) => self.on_error(e),
                }
            }
            Event::Images { epoch, result } => {
                self.in_flight.remove("images");
                if epoch == self.epoch {
                    match result {
                        Ok(v) => {
                            self.images = v;
                            self.images_loaded = true;
                        }
                        Err(e) => self.on_error(e),
                    }
                }
            }
            Event::Volumes { epoch, result } => {
                self.in_flight.remove("volumes");
                if epoch == self.epoch {
                    match result {
                        Ok(mut v) => {
                            if let Some(d) = &self.disk {
                                for vol in &mut v {
                                    vol.size = d.volume_sizes.get(&vol.name).copied();
                                }
                            }
                            self.volumes = v;
                            self.volumes_loaded = true;
                        }
                        Err(e) => self.on_error(e),
                    }
                }
            }
            Event::Networks { epoch, result } => {
                self.in_flight.remove("networks");
                if epoch == self.epoch {
                    match result {
                        Ok(v) => {
                            self.networks = v;
                            self.networks_loaded = true;
                        }
                        Err(e) => self.on_error(e),
                    }
                }
            }
            Event::Disk { epoch, result } => {
                self.in_flight.remove("disk");
                if epoch == self.epoch {
                    match result {
                        Ok(d) => {
                            for vol in &mut self.volumes {
                                vol.size = d.volume_sizes.get(&vol.name).copied();
                            }
                            self.disk = Some(d);
                        }
                        Err(e) => self.on_error(e),
                    }
                }
            }
            Event::Inspect { epoch, id, result } => {
                self.inspect_pending.remove(&id);
                if epoch == self.epoch {
                    self.inspect.insert(id, result.map_err(|e| e.to_string()));
                }
            }
            Event::Op {
                epoch,
                label,
                result,
            } => {
                self.busy = self.busy.saturating_sub(1);
                if epoch != self.epoch {
                    return;
                }
                match result {
                    Ok(msg) => self.toast(msg, false),
                    Err(e) => {
                        if e.is_connection() {
                            self.on_error(e);
                        } else {
                            self.toast(format!("Could not {label}: {e}"), true);
                        }
                    }
                }
                self.timers = Timers::default();
                self.fetch_disk_if_loaded();
            }
            Event::StatsEnded { epoch, id } => {
                if epoch == self.epoch {
                    self.stats_tasks.remove(&id);
                }
            }
        }
    }

    fn fetch_disk_if_loaded(&mut self) {
        if self.disk.is_some() {
            self.fetch_disk();
        }
    }

    fn on_error(&mut self, e: EngineError) {
        if e.is_connection() {
            if self.is_connected() || matches!(self.conn, Conn::Connecting | Conn::Searching) {
                let attempts = 0;
                self.go_down(e.to_string(), attempts);
            }
        } else {
            self.toast(e.to_string(), true);
        }
    }

    /// Opens stats streams for running containers and closes those of stopped/removed ones.
    fn sync_stats(&mut self) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let active: Vec<String> = self
            .containers
            .iter()
            .filter(|c| c.state.is_active() || c.state == ContainerState::Paused)
            .map(|c| c.id.clone())
            .collect();
        let alive: HashSet<&String> = active.iter().collect();
        let stale: Vec<String> = self
            .stats_tasks
            .keys()
            .filter(|k| !alive.contains(k))
            .cloned()
            .collect();
        for id in stale {
            if let Some(h) = self.stats_tasks.remove(&id) {
                h.abort();
            }
        }
        {
            let mut store = self.stats.lock().unwrap();
            let all: HashSet<&String> = self.containers.iter().map(|c| &c.id).collect();
            store.retain(|k, _| all.contains(k));
        }
        for id in active {
            if self.stats_tasks.len() >= MAX_STATS_STREAMS {
                break;
            }
            if self.stats_tasks.contains_key(&id) {
                continue;
            }
            let (store, tx, repaint, epoch, engine, started) = (
                self.stats.clone(),
                self.tx.clone(),
                self.repaint.clone(),
                self.epoch,
                engine.clone(),
                self.started,
            );
            let id2 = id.clone();
            let task = self.handle.spawn(async move {
                let mut stream = engine.stats(&id2);
                let mut last_paint = Instant::now();
                while let Some(Ok(sample)) = stream.next().await {
                    let t = started.elapsed().as_secs_f64();
                    if let Ok(mut m) = store.lock() {
                        m.entry(id2.clone()).or_default().push(sample, t);
                    }
                    if last_paint.elapsed() > Duration::from_millis(500) {
                        repaint();
                        last_paint = Instant::now();
                    }
                }
                Self::send_from(&tx, &repaint, Event::StatsEnded { epoch, id: id2 });
            });
            self.stats_tasks.insert(id, task.abort_handle());
        }
    }

    // ---- derived data -----------------------------------------------------------------------

    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for ct in &self.containers {
            match ct.state {
                ContainerState::Running | ContainerState::Restarting => c.running += 1,
                ContainerState::Paused => c.paused += 1,
                _ => c.stopped += 1,
            }
        }
        c
    }

    /// Total CPU (100 = one core) and memory of all running containers, from the latest samples.
    pub fn usage_totals(&self) -> (f64, u64) {
        let store = self.stats.lock().unwrap();
        let mut cpu = 0.0;
        let mut mem = 0;
        for c in self.containers.iter().filter(|c| c.state.is_active()) {
            if let Some(s) = store.get(&c.id).and_then(|h| h.last) {
                cpu += s.cpu_percent;
                mem += s.mem_usage;
            }
        }
        (cpu, mem)
    }

    /// Ids of images some container uses.
    pub fn images_in_use(&self) -> HashSet<&str> {
        self.containers
            .iter()
            .map(|c| c.image_id.as_str())
            .collect()
    }

    /// Containers (names) using a volume.
    pub fn volume_users(&self, volume: &str) -> Vec<&str> {
        self.containers
            .iter()
            .filter(|c| c.mounts.iter().any(|m| m.name.as_deref() == Some(volume)))
            .map(|c| c.name.as_str())
            .collect()
    }

    pub fn network_users(&self, network: &str) -> Vec<&str> {
        self.containers
            .iter()
            .filter(|c| c.networks.iter().any(|n| n == network))
            .map(|c| c.name.as_str())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub running: usize,
    pub paused: usize,
    pub stopped: usize,
}

/// "stop 3 containers" -> "Stopped 3 containers". Falls back to the label with a capital.
fn past_tense(label: &str, done: usize) -> String {
    let (verb, rest) = label.split_once(' ').unwrap_or((label, ""));
    let past = match verb {
        "start" => "Started".to_string(),
        "stop" => "Stopped".to_string(),
        "restart" => "Restarted".to_string(),
        "pause" => "Paused".to_string(),
        "unpause" => "Unpaused".to_string(),
        "kill" => "Killed".to_string(),
        "remove" => "Removed".to_string(),
        other => {
            let mut c = other.chars();
            c.next().map_or(String::new(), |f| {
                f.to_uppercase().collect::<String>() + c.as_str()
            })
        }
    };
    let _ = done;
    format!("{past} {rest}").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoint::Source;
    use crate::engine::fake::FakeEngine;
    use crate::worker::Backend;

    struct Rig {
        _backend: Backend,
        core: Core,
        engine: Arc<FakeEngine>,
    }

    fn rig() -> Rig {
        let backend = Backend::start().unwrap();
        let engine = Arc::new(FakeEngine::fast());
        let e2 = engine.clone();
        let connector: Connector = Arc::new(move |_ep| Ok(e2.clone() as SharedEngine));
        let mut core = Core::new(backend.handle(), Arc::new(|| {}), connector);
        core.set_endpoints(vec![
            Endpoint::new("Fake A", "tcp://a:1", Source::Custom),
            Endpoint::new("Fake B", "tcp://b:1", Source::Custom),
        ]);
        Rig {
            _backend: backend,
            core,
            engine,
        }
    }

    fn pump(core: &mut Core, cond: impl Fn(&Core) -> bool) -> bool {
        for _ in 0..400 {
            core.poll();
            core.tick(Wants {
                images: true,
                volumes: true,
                networks: true,
                info: true,
            });
            if cond(core) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn probes_connects_and_loads_everything() {
        let mut r = rig();
        r.core.start_probe(Some("tcp://b:1"));
        assert!(pump(&mut r.core, |c| c.is_connected()
            && c.containers_loaded
            && c.images_loaded
            && c.volumes_loaded
            && c.networks_loaded));
        // The preferred (last used) endpoint wins when both answer.
        assert_eq!(r.core.active_endpoint().unwrap().host, "tcp://b:1");
        assert_eq!(r.core.containers.len(), 8);
        assert_eq!(
            r.core.counts(),
            Counts {
                running: 5,
                paused: 1,
                stopped: 2
            }
        );
        assert!(r.core.info.as_ref().unwrap().version.starts_with("28"));
        assert_eq!(r.core.reachable.get("tcp://a:1"), Some(&true));
    }

    #[test]
    fn stats_streams_follow_running_containers() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| {
            c.is_connected() && c.stats.lock().unwrap().len() >= 6
        }));
        // Paused containers keep a stream; stopped ones do not.
        let stats = r.core.stats.lock().unwrap();
        let stopped = r
            .core
            .containers
            .iter()
            .find(|c| c.name == "scratch-alpine")
            .unwrap();
        assert!(!stats.contains_key(&stopped.id));
        let db = r
            .core
            .containers
            .iter()
            .find(|c| c.name == "shop-db-1")
            .unwrap();
        assert!(!stats[&db.id].cpu.points.is_empty());
        drop(stats);
        let (cpu, mem) = r.core.usage_totals();
        assert!(cpu > 0.0 && mem > 0);
    }

    #[test]
    fn container_actions_change_state_and_toast() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.containers_loaded));
        let ids: Vec<String> = r
            .core
            .containers
            .iter()
            .filter(|c| c.state == ContainerState::Running)
            .take(2)
            .map(|c| c.id.clone())
            .collect();
        r.core.container_action(ids.clone(), ContainerAction::Stop);
        assert!(pump(&mut r.core, |c| c
            .toasts
            .iter()
            .any(|t| t.text.starts_with("Stopped"))));
        assert!(pump(&mut r.core, |c| c.counts().running == 3));
        assert_eq!(
            r.engine.container_state(&ids[0]),
            Some(ContainerState::Exited)
        );
        assert_eq!(r.engine.actions.lock().unwrap().len(), 2);
    }

    #[test]
    fn engine_errors_become_toasts_not_disconnects() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.containers_loaded));
        let running = r
            .core
            .containers
            .iter()
            .find(|c| c.state == ContainerState::Running)
            .unwrap()
            .id
            .clone();
        r.core.container_action(
            vec![running],
            ContainerAction::Remove {
                force: false,
                volumes: false,
            },
        );
        assert!(pump(&mut r.core, |c| c
            .toasts
            .iter()
            .any(|t| t.error && t.text.contains("container is running"))));
        assert!(r.core.is_connected());
    }

    #[test]
    fn losing_and_regaining_the_engine() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.containers_loaded));
        r.engine.set_online(false);
        assert!(pump(&mut r.core, |c| matches!(c.conn, Conn::Down { .. })));
        // Stale data stays visible under the reconnect banner.
        assert!(r.core.ever_connected);
        assert!(r.core.retry_in().is_some());
        r.engine.set_online(true);
        // Retries are timed (2 s first); just wait for them.
        let mut ok = false;
        for _ in 0..600 {
            r.core.poll();
            r.core.tick(Wants::default());
            if r.core.is_connected() {
                ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ok, "did not reconnect");
    }

    #[test]
    fn nothing_reachable_reports_a_reason() {
        let mut r = rig();
        r.engine.set_online(false);
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| matches!(c.conn, Conn::Down { .. })));
        assert!(!r.core.ever_connected);
        let Conn::Down { error, .. } = &r.core.conn else {
            unreachable!()
        };
        assert!(error.contains("not running"));
        assert_eq!(r.core.reachable.get("tcp://a:1"), Some(&false));
    }

    #[test]
    fn switching_engines_drops_old_state_and_late_events() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.containers_loaded));
        let gen_before = r.core.epoch;
        r.core.select(1);
        assert!(r.core.containers.is_empty());
        assert!(r.core.epoch > gen_before);
        assert!(pump(&mut r.core, |c| c.containers_loaded));
        assert_eq!(r.core.active, Some(1));
    }

    #[test]
    fn pulling_reports_progress_and_adds_the_image() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.images_loaded));
        let before = r.core.images.len();
        r.core.pull("busybox:1.36");
        assert!(pump(&mut r.core, |c| c
            .toasts
            .iter()
            .any(|t| t.text == "Pulled busybox:1.36")));
        let p = r.core.pulls[0].lock().unwrap();
        assert!(p.done);
        assert_eq!(p.layers.len(), 3);
        assert_eq!(p.progress(), 1.0);
        drop(p);
        assert!(pump(&mut r.core, |c| c.images.len() == before + 1));
    }

    #[test]
    fn failed_pull_shows_the_engine_message() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.images_loaded));
        r.core.pull("does-not-exist/app");
        assert!(pump(&mut r.core, |c| c
            .toasts
            .iter()
            .any(|t| t.error && t.text.contains("pull access denied"))));
        let p = r.core.pulls[0].lock().unwrap();
        assert!(p.error.is_some());
    }

    #[test]
    fn prune_and_usage_helpers() {
        let mut r = rig();
        r.core.start_probe(None);
        assert!(pump(&mut r.core, |c| c.images_loaded
            && c.volumes_loaded
            && c.networks_loaded));
        assert_eq!(r.core.volume_users("shop_pgdata"), vec!["shop-db-1"]);
        assert!(r.core.volume_users("legacy_uploads").is_empty());
        assert!(r.core.network_users("shop_default").len() == 4);
        r.core.prune(PruneKind::Images { all: false });
        assert!(pump(&mut r.core, |c| c
            .toasts
            .iter()
            .any(|t| t.text.starts_with("Removed 1 item"))));
        r.core.fetch_disk();
        assert!(pump(&mut r.core, |c| c.disk.is_some()));
        let d = r.core.disk.as_ref().unwrap();
        assert!(d.total() > 0);
        assert!(r.core.volumes.iter().all(|v| v.size.is_some()));
    }

    #[test]
    fn past_tense_labels() {
        assert_eq!(past_tense("stop 3 containers", 3), "Stopped 3 containers");
        assert_eq!(past_tense("restart shop-web-1", 1), "Restarted shop-web-1");
    }
}

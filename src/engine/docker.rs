//! The production engine: the Docker Engine API through bollard. Works against Docker, Podman
//! (its Docker-compatible socket), Colima, OrbStack and Rancher Desktop alike.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bollard::Docker;
use bollard::container::LogOutput;
use bollard::exec::{CreateExecOptions, ResizeExecOptions, StartExecOptions, StartExecResults};
use bollard::models::{
    ContainerStatsResponse, ContainerSummary, ContainerSummaryStateEnum, ImageSummary,
    Network as ApiNetwork, NetworkCreateRequest, PortSummaryTypeEnum, SystemDataUsageResponse,
    SystemInfo, SystemVersion, Volume as ApiVolume, VolumeCreateRequest,
};
use bollard::query_parameters::{
    CreateImageOptionsBuilder, InspectContainerOptions, KillContainerOptions,
    ListContainersOptionsBuilder, ListImagesOptionsBuilder, ListNetworksOptions,
    ListVolumesOptions, LogsOptionsBuilder, PruneImagesOptionsBuilder,
    RemoveContainerOptionsBuilder, RemoveImageOptionsBuilder, RemoveVolumeOptionsBuilder,
    StartContainerOptions, StatsOptionsBuilder,
};
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use tokio::io::AsyncWriteExt;
use tokio::sync::OnceCell;

use super::{Engine, EngineError, ExecInput, ExecSession, Result};
use crate::endpoint::Endpoint;
use crate::model::*;
use crate::stats::cpu_percent;

const REQUEST_TIMEOUT_SECS: u64 = 120;
const INFO_TIMEOUT: Duration = Duration::from_secs(10);

struct Inner {
    base: Docker,
    /// The client after API version negotiation. Filled on first use, so a daemon that is down
    /// at startup is simply retried by the next call.
    client: OnceCell<Docker>,
}

pub struct DockerEngine {
    inner: Arc<Inner>,
}

impl DockerEngine {
    /// Builds a client for `ep`. Nothing is sent yet; the first call connects.
    pub fn connect(ep: &Endpoint) -> Result<Self> {
        let base = build_client(ep)?;
        Ok(Self {
            inner: Arc::new(Inner {
                base,
                client: OnceCell::new(),
            }),
        })
    }

    async fn docker(&self) -> Result<Docker> {
        client(&self.inner).await
    }
}

async fn client(inner: &Inner) -> Result<Docker> {
    inner
        .client
        .get_or_try_init(|| async {
            inner
                .base
                .clone()
                .negotiate_version()
                .await
                .map_err(map_err)
        })
        .await
        .cloned()
}

fn build_client(ep: &Endpoint) -> Result<Docker> {
    let version = bollard::API_DEFAULT_VERSION;
    let host = ep.host.as_str();
    let fail = |e: bollard::errors::Error| EngineError::Unreachable(format!("{host}: {e}"));
    match ep.scheme() {
        "npipe" => {
            #[cfg(windows)]
            {
                Docker::connect_with_named_pipe(host, REQUEST_TIMEOUT_SECS, version).map_err(fail)
            }
            #[cfg(not(windows))]
            {
                let _ = (version, fail);
                Err(EngineError::Unreachable(
                    "named pipes only exist on Windows".into(),
                ))
            }
        }
        "unix" => {
            #[cfg(unix)]
            {
                Docker::connect_with_unix(host, REQUEST_TIMEOUT_SECS, version).map_err(fail)
            }
            #[cfg(not(unix))]
            {
                let _ = (version, fail);
                Err(EngineError::Unreachable(
                    "unix sockets are not available on this system".into(),
                ))
            }
        }
        "tcp" | "http" | "https" => match &ep.tls {
            Some(tls) => {
                let ca = tls.ca.as_deref().ok_or_else(|| {
                    EngineError::Other(
                        "TLS needs a CA file (ca.pem) next to the client certificate".into(),
                    )
                })?;
                Docker::connect_with_ssl(
                    host,
                    &tls.key,
                    &tls.cert,
                    ca,
                    REQUEST_TIMEOUT_SECS,
                    version,
                )
                .map_err(fail)
            }
            None if ep.scheme() == "https" => Err(EngineError::Other(
                "https:// endpoints need client certificate files (ca.pem, cert.pem, key.pem)"
                    .into(),
            )),
            None => Docker::connect_with_http(host, REQUEST_TIMEOUT_SECS, version).map_err(fail),
        },
        "ssh" => {
            #[cfg(feature = "ssh")]
            {
                Docker::connect_with_ssh(host, REQUEST_TIMEOUT_SECS, version, None).map_err(fail)
            }
            #[cfg(not(feature = "ssh"))]
            {
                let _ = (version, fail);
                Err(EngineError::Other(
                    "ssh:// needs a build with `--features ssh`; or forward the socket and use unix:// / tcp://".into(),
                ))
            }
        }
        other => Err(EngineError::Other(format!(
            "unsupported endpoint scheme `{other}`"
        ))),
    }
}

/// bollard error -> something the UI can show. Transport failures are `Unreachable` so the
/// reconnect logic kicks in; everything the engine answered is `Api`.
pub fn map_err(e: bollard::errors::Error) -> EngineError {
    use bollard::errors::Error as E;
    match e {
        E::DockerResponseServerError {
            status_code,
            message,
        } => EngineError::Api {
            status: status_code,
            message: clean_message(&message),
        },
        E::IOError { err } => EngineError::Unreachable(err.to_string()),
        E::HyperLegacyError { err } => EngineError::Unreachable(root_cause(&err)),
        E::HyperResponseError { err } => EngineError::Unreachable(root_cause(&err)),
        E::RequestTimeoutError => {
            EngineError::Unreachable("the engine did not answer in time".into())
        }
        E::SocketNotFoundError(p) => EngineError::Unreachable(format!("socket not found: {p}")),
        E::DockerStreamError { error } => EngineError::Other(clean_message(&error)),
        other => EngineError::Other(other.to_string()),
    }
}

fn root_cause(e: &dyn std::error::Error) -> String {
    let mut last = e.to_string();
    let mut cur = e.source();
    while let Some(s) = cur {
        last = s.to_string();
        cur = s.source();
    }
    last
}

/// Engines answer `{"message":"..."}` or plain text; bollard usually unwraps the JSON already.
fn clean_message(m: &str) -> String {
    let m = m.trim();
    if m.starts_with('{')
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(m)
        && let Some(s) = v.get("message").and_then(|s| s.as_str())
    {
        return s.trim().to_string();
    }
    m.to_string()
}

/// A stream whose first step is async (connect + negotiate); a failure becomes one `Err` item.
fn lazy<T: Send + 'static>(
    fut: impl Future<Output = Result<BoxStream<'static, Result<T>>>> + Send + 'static,
) -> BoxStream<'static, Result<T>> {
    stream::once(fut)
        .flat_map(|r| match r {
            Ok(s) => s,
            Err(e) => stream::once(std::future::ready(Err(e))).boxed(),
        })
        .boxed()
}

// ---------------------------------------------------------------------------------------------
// Conversions (pure, unit-tested below)
// ---------------------------------------------------------------------------------------------

pub fn state_from(s: Option<&ContainerSummaryStateEnum>) -> ContainerState {
    use ContainerSummaryStateEnum as S;
    match s {
        Some(S::RUNNING) => ContainerState::Running,
        Some(S::PAUSED) => ContainerState::Paused,
        Some(S::RESTARTING) => ContainerState::Restarting,
        Some(S::EXITED) | Some(S::STOPPED) => ContainerState::Exited,
        Some(S::CREATED) => ContainerState::Created,
        Some(S::REMOVING) => ContainerState::Removing,
        Some(S::DEAD) => ContainerState::Dead,
        _ => ContainerState::Unknown,
    }
}

pub fn container_from(c: ContainerSummary) -> Container {
    let name = c
        .names
        .as_ref()
        .and_then(|n| n.first())
        .map(|n| n.trim_start_matches('/').to_string())
        .unwrap_or_default();
    let mut ports: Vec<PortMapping> = Vec::new();
    for p in c.ports.unwrap_or_default() {
        let proto = match p.typ {
            Some(PortSummaryTypeEnum::UDP) => "udp",
            Some(PortSummaryTypeEnum::SCTP) => "sctp",
            _ => "tcp",
        };
        let m = PortMapping {
            ip: p.ip.filter(|ip| !ip.is_empty()),
            private_port: p.private_port,
            public_port: p.public_port,
            proto: proto.to_string(),
        };
        // Engines list a published port twice (0.0.0.0 and ::); show it once.
        let dup = ports.iter().any(|q| {
            q.private_port == m.private_port && q.public_port == m.public_port && q.proto == m.proto
        });
        if !dup {
            ports.push(m);
        }
    }
    ports.sort_by_key(|p| (p.private_port, p.public_port, p.proto.clone()));
    let mounts = c
        .mounts
        .unwrap_or_default()
        .into_iter()
        .map(|m| MountInfo {
            kind: m.typ.unwrap_or_default(),
            name: m.name.filter(|n| !n.is_empty()),
            source: m.source.unwrap_or_default(),
            destination: m.destination.unwrap_or_default(),
            read_only: m.rw == Some(false),
        })
        .collect();
    let mut networks: Vec<String> = c
        .network_settings
        .and_then(|n| n.networks)
        .map(|n| n.into_keys().collect())
        .unwrap_or_default();
    networks.sort();
    Container {
        id: c.id.unwrap_or_default(),
        name,
        image: c.image.unwrap_or_default(),
        image_id: c.image_id.unwrap_or_default(),
        command: c.command.unwrap_or_default(),
        created: c.created.unwrap_or(0),
        state: state_from(c.state.as_ref()),
        status: c.status.unwrap_or_default(),
        ports,
        labels: c.labels.unwrap_or_default().into_iter().collect(),
        mounts,
        networks,
    }
}

pub fn image_from(i: ImageSummary) -> Image {
    Image {
        id: i.id,
        repo_tags: i.repo_tags,
        repo_digests: i.repo_digests,
        size: i.size.max(0) as u64,
        created: i.created,
    }
}

pub fn volume_from(v: ApiVolume) -> Volume {
    let size = v
        .usage_data
        .as_ref()
        .map(|u| u.size)
        .filter(|s| *s >= 0)
        .map(|s| s as u64);
    Volume {
        name: v.name,
        driver: v.driver,
        mountpoint: v.mountpoint,
        created: v.created_at.unwrap_or_default(),
        scope: v.scope.map(|s| s.to_string()).unwrap_or_default(),
        labels: v.labels.into_iter().collect::<BTreeMap<_, _>>(),
        size,
    }
}

pub fn network_from(n: ApiNetwork) -> Network {
    let subnets = n
        .ipam
        .and_then(|i| i.config)
        .map(|c| c.into_iter().filter_map(|c| c.subnet).collect())
        .unwrap_or_default();
    Network {
        id: n.id.unwrap_or_default(),
        name: n.name.unwrap_or_default(),
        driver: n.driver.unwrap_or_default(),
        scope: n.scope.unwrap_or_default(),
        internal: n.internal.unwrap_or(false),
        subnets,
        created: n.created.unwrap_or_default(),
    }
}

pub fn info_from(i: SystemInfo, v: SystemVersion) -> EngineInfo {
    let podman = v.components.as_ref().is_some_and(|c| {
        c.iter()
            .any(|c| c.name.to_ascii_lowercase().contains("podman"))
    }) || i
        .operating_system
        .as_deref()
        .is_some_and(|o| o.to_ascii_lowercase().contains("podman"));
    let engine_component = v.components.as_ref().and_then(|c| {
        c.iter()
            .find(|c| c.name.contains("Engine"))
            .or_else(|| c.first())
    });
    let version = engine_component
        .map(|c| c.version.clone())
        .or(v.version.clone())
        .or(i.server_version.clone())
        .unwrap_or_default();
    EngineInfo {
        engine_name: if podman {
            "Podman Engine"
        } else {
            "Docker Engine"
        }
        .to_string(),
        version,
        api_version: v.api_version.unwrap_or_default(),
        os: i.operating_system.unwrap_or_default(),
        os_type: i.os_type.unwrap_or_default(),
        arch: i.architecture.unwrap_or_default(),
        kernel: i.kernel_version.unwrap_or_default(),
        hostname: i.name.unwrap_or_default(),
        cpus: i.ncpu.unwrap_or(0).max(0) as u32,
        mem_total: i.mem_total.unwrap_or(0).max(0) as u64,
        storage_driver: i.driver.unwrap_or_default(),
        root_dir: i.docker_root_dir.unwrap_or_default(),
        containers: i.containers.unwrap_or(0).max(0) as u64,
        containers_running: i.containers_running.unwrap_or(0).max(0) as u64,
        containers_paused: i.containers_paused.unwrap_or(0).max(0) as u64,
        containers_stopped: i.containers_stopped.unwrap_or(0).max(0) as u64,
        images: i.images.unwrap_or(0).max(0) as u64,
        is_podman: podman,
    }
}

/// Docker CLI's numbers: CPU as a share of the host's CPU time, memory without reclaimable
/// page cache, network summed over interfaces.
pub fn stats_from(r: &ContainerStatsResponse) -> StatsSample {
    let cpu = r.cpu_stats.as_ref();
    let pre = r.precpu_stats.as_ref();
    let total = |s: Option<&bollard::models::ContainerCpuStats>| {
        s.and_then(|s| s.cpu_usage.as_ref())
            .and_then(|u| u.total_usage)
            .unwrap_or(0)
    };
    let system = |s: Option<&bollard::models::ContainerCpuStats>| {
        s.and_then(|s| s.system_cpu_usage).unwrap_or(0)
    };
    let online = cpu
        .and_then(|c| c.online_cpus)
        .filter(|n| *n > 0)
        .or_else(|| {
            cpu.and_then(|c| c.cpu_usage.as_ref())
                .and_then(|u| u.percpu_usage.as_ref())
                .map(|p| p.len() as u32)
        })
        .unwrap_or(1);
    let cpu_pct = if system(pre) == 0 {
        0.0
    } else {
        cpu_percent(total(cpu), total(pre), system(cpu), system(pre), online)
    };

    let mem = r.memory_stats.as_ref();
    let usage = mem.and_then(|m| m.usage).unwrap_or(0);
    let cache = mem
        .and_then(|m| m.stats.as_ref())
        .and_then(|s| {
            s.get("inactive_file")
                .or_else(|| s.get("total_inactive_file"))
        })
        .copied()
        .unwrap_or(0);
    let mem_usage = if cache < usage { usage - cache } else { usage };

    let (mut rx, mut tx) = (0u64, 0u64);
    for n in r.networks.iter().flat_map(|n| n.values()) {
        rx += n.rx_bytes.unwrap_or(0);
        tx += n.tx_bytes.unwrap_or(0);
    }
    let (mut read, mut write) = (0u64, 0u64);
    for e in r
        .blkio_stats
        .as_ref()
        .and_then(|b| b.io_service_bytes_recursive.as_ref())
        .into_iter()
        .flatten()
    {
        match e.op.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("read") => read += e.value.unwrap_or(0),
            Some("write") => write += e.value.unwrap_or(0),
            _ => {}
        }
    }
    StatsSample {
        cpu_percent: cpu_pct,
        mem_usage,
        mem_limit: mem.and_then(|m| m.limit).unwrap_or(0),
        net_rx: rx,
        net_tx: tx,
        block_read: read,
        block_write: write,
        pids: r.pids_stats.as_ref().and_then(|p| p.current).unwrap_or(0),
    }
}

pub fn log_chunk(o: LogOutput) -> LogChunk {
    match o {
        LogOutput::StdErr { message } => LogChunk {
            stderr: true,
            data: message.to_vec(),
        },
        LogOutput::StdOut { message }
        | LogOutput::StdIn { message }
        | LogOutput::Console { message } => LogChunk {
            stderr: false,
            data: message.to_vec(),
        },
    }
}

pub fn pull_event(i: bollard::models::CreateImageInfo) -> PullEvent {
    PullEvent {
        id: i.id,
        status: i.status.unwrap_or_default(),
        current: i
            .progress_detail
            .as_ref()
            .and_then(|p| p.current)
            .unwrap_or(0)
            .max(0) as u64,
        total: i
            .progress_detail
            .as_ref()
            .and_then(|p| p.total)
            .unwrap_or(0)
            .max(0) as u64,
        error: i.error_detail.and_then(|e| e.message),
    }
}

fn usage_row(
    count: Option<i64>,
    active: Option<i64>,
    size: Option<i64>,
    reclaimable: Option<i64>,
) -> UsageRow {
    let u = |v: Option<i64>| v.unwrap_or(0).max(0) as u64;
    UsageRow {
        count: u(count),
        active: u(active),
        size: u(size),
        reclaimable: u(reclaimable),
    }
}

/// `Some` for the API 1.52+ shape; `None` when the engine answered in the older shape (which
/// bollard's current models cannot read), so the caller falls back to summing the lists.
pub fn disk_usage_from(r: SystemDataUsageResponse) -> Option<DiskUsage> {
    if r.image_usage.is_none()
        && r.container_usage.is_none()
        && r.volume_usage.is_none()
        && r.build_cache_usage.is_none()
    {
        return None;
    }
    let row = |u: &Option<bollard::models::ImagesDiskUsage>| {
        u.as_ref()
            .map(|u| usage_row(u.total_count, u.active_count, u.total_size, u.reclaimable))
            .unwrap_or_default()
    };
    let mut du = DiskUsage {
        images: row(&r.image_usage),
        ..Default::default()
    };
    if let Some(c) = &r.container_usage {
        du.containers = usage_row(c.total_count, c.active_count, c.total_size, c.reclaimable);
    }
    if let Some(v) = &r.volume_usage {
        du.volumes = usage_row(v.total_count, v.active_count, v.total_size, v.reclaimable);
        for item in v.items.iter().flatten() {
            let name = item.get("Name").and_then(|n| n.as_str());
            let size = item
                .get("UsageData")
                .and_then(|u| u.get("Size"))
                .and_then(|s| s.as_i64())
                .filter(|s| *s >= 0);
            if let (Some(name), Some(size)) = (name, size) {
                du.volume_sizes.insert(name.to_string(), size as u64);
            }
        }
    }
    if let Some(b) = &r.build_cache_usage {
        du.build_cache = usage_row(b.total_count, b.active_count, b.total_size, b.reclaimable);
    }
    Some(du)
}

// ---------------------------------------------------------------------------------------------

#[async_trait]
impl Engine for DockerEngine {
    async fn info(&self) -> Result<EngineInfo> {
        let work = async {
            let d = self.docker().await?;
            let (info, version) = tokio::try_join!(d.info(), d.version()).map_err(map_err)?;
            Ok(info_from(info, version))
        };
        tokio::time::timeout(INFO_TIMEOUT, work)
            .await
            .unwrap_or_else(|_| {
                Err(EngineError::Unreachable(
                    "the engine did not answer in time".into(),
                ))
            })
    }

    async fn list_containers(&self) -> Result<Vec<Container>> {
        let d = self.docker().await?;
        let opts = ListContainersOptionsBuilder::new().all(true).build();
        let list = d.list_containers(Some(opts)).await.map_err(map_err)?;
        Ok(list.into_iter().map(container_from).collect())
    }

    async fn inspect_container(&self, id: &str) -> Result<serde_json::Value> {
        let d = self.docker().await?;
        let r = d
            .inspect_container(id, None::<InspectContainerOptions>)
            .await
            .map_err(map_err)?;
        serde_json::to_value(r).map_err(|e| EngineError::other(e.to_string()))
    }

    async fn container_action(&self, id: &str, action: ContainerAction) -> Result<()> {
        let d = self.docker().await?;
        let r = match action {
            ContainerAction::Start => d
                .start_container(id, None::<StartContainerOptions>)
                .await
                .map(|_| ()),
            ContainerAction::Stop => d.stop_container(id, None).await.map(|_| ()),
            ContainerAction::Restart => d.restart_container(id, None).await,
            ContainerAction::Pause => d.pause_container(id).await,
            ContainerAction::Unpause => d.unpause_container(id).await,
            ContainerAction::Kill => d.kill_container(id, None::<KillContainerOptions>).await,
            ContainerAction::Remove { force, volumes } => {
                let o = RemoveContainerOptionsBuilder::new()
                    .force(force)
                    .v(volumes)
                    .build();
                d.remove_container(id, Some(o)).await
            }
        };
        r.map_err(map_err)
    }

    fn stats(&self, id: &str) -> BoxStream<'static, Result<StatsSample>> {
        let inner = self.inner.clone();
        let id = id.to_string();
        lazy(async move {
            let d = client(&inner).await?;
            let opts = StatsOptionsBuilder::new().stream(true).build();
            let s = d
                .stats(&id, Some(opts))
                .map(|r| r.map(|s| stats_from(&s)).map_err(map_err))
                .boxed();
            Ok(s)
        })
    }

    fn logs(&self, id: &str, opts: LogOptions) -> BoxStream<'static, Result<LogChunk>> {
        let inner = self.inner.clone();
        let id = id.to_string();
        lazy(async move {
            let d = client(&inner).await?;
            let tail = opts
                .tail
                .map(|n| n.to_string())
                .unwrap_or_else(|| "all".into());
            let o = LogsOptionsBuilder::new()
                .follow(opts.follow)
                .stdout(true)
                .stderr(true)
                .timestamps(opts.timestamps)
                .tail(&tail)
                .build();
            let s = d
                .logs(&id, Some(o))
                .map(|r| r.map(log_chunk).map_err(map_err))
                .boxed();
            Ok(s)
        })
    }

    async fn exec(&self, id: &str, cmd: Vec<String>, cols: u16, rows: u16) -> Result<ExecSession> {
        let d = self.docker().await?;
        let created = d
            .create_exec(
                id,
                CreateExecOptions::<String> {
                    attach_stdin: Some(true),
                    attach_stdout: Some(true),
                    attach_stderr: Some(true),
                    tty: Some(true),
                    cmd: Some(cmd),
                    env: Some(vec!["TERM=xterm-256color".into()]),
                    ..Default::default()
                },
            )
            .await
            .map_err(map_err)?;
        let started = d
            .start_exec(
                &created.id,
                Some(StartExecOptions {
                    detach: false,
                    tty: true,
                    output_capacity: None,
                }),
            )
            .await
            .map_err(map_err)?;
        let (output, mut input) = match started {
            StartExecResults::Attached { output, input } => (output, input),
            StartExecResults::Detached => {
                return Err(EngineError::other("the engine detached the shell"));
            }
        };
        // The process needs its size right after it starts, not only when the window changes.
        let _ = d
            .resize_exec(
                &created.id,
                ResizeExecOptions {
                    height: rows,
                    width: cols,
                },
            )
            .await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<ExecInput>();
        let d2 = d.clone();
        let exec_id = created.id.clone();
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                match msg {
                    ExecInput::Data(bytes) => {
                        if input.write_all(&bytes).await.is_err() || input.flush().await.is_err() {
                            break;
                        }
                    }
                    ExecInput::Resize { cols, rows } => {
                        let _ = d2
                            .resize_exec(
                                &exec_id,
                                ResizeExecOptions {
                                    height: rows,
                                    width: cols,
                                },
                            )
                            .await;
                    }
                    ExecInput::Close => {
                        let _ = input.shutdown().await;
                        break;
                    }
                }
            }
        });
        Ok(ExecSession {
            output: output
                .map(|r| r.map(|o| o.as_ref().to_vec()).map_err(map_err))
                .boxed(),
            input: tx,
        })
    }

    async fn list_images(&self) -> Result<Vec<Image>> {
        let d = self.docker().await?;
        let list = d
            .list_images(None::<bollard::query_parameters::ListImagesOptions>)
            .await
            .map_err(map_err)?;
        Ok(list.into_iter().map(image_from).collect())
    }

    fn pull_image(&self, reference: &str) -> BoxStream<'static, Result<PullEvent>> {
        let inner = self.inner.clone();
        let (name, tag) = crate::format::split_reference(reference);
        lazy(async move {
            let d = client(&inner).await?;
            let o = CreateImageOptionsBuilder::new()
                .from_image(&name)
                .tag(&tag)
                .build();
            let s = d
                .create_image(Some(o), None, None)
                .map(|r| r.map(pull_event).map_err(map_err))
                .boxed();
            Ok(s)
        })
    }

    async fn remove_image(&self, id: &str, force: bool) -> Result<()> {
        let d = self.docker().await?;
        let o = RemoveImageOptionsBuilder::new().force(force).build();
        d.remove_image(id, Some(o), None).await.map_err(map_err)?;
        Ok(())
    }

    async fn list_volumes(&self) -> Result<Vec<Volume>> {
        let d = self.docker().await?;
        let r = d
            .list_volumes(None::<ListVolumesOptions>)
            .await
            .map_err(map_err)?;
        let mut v: Vec<Volume> = r
            .volumes
            .unwrap_or_default()
            .into_iter()
            .map(volume_from)
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    }

    async fn create_volume(&self, name: &str) -> Result<()> {
        let d = self.docker().await?;
        d.create_volume(VolumeCreateRequest {
            name: Some(name.to_string()),
            ..Default::default()
        })
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn remove_volume(&self, name: &str, force: bool) -> Result<()> {
        let d = self.docker().await?;
        let o = RemoveVolumeOptionsBuilder::new().force(force).build();
        d.remove_volume(name, Some(o)).await.map_err(map_err)
    }

    async fn list_networks(&self) -> Result<Vec<Network>> {
        let d = self.docker().await?;
        let r = d
            .list_networks(None::<ListNetworksOptions>)
            .await
            .map_err(map_err)?;
        let mut v: Vec<Network> = r.into_iter().map(network_from).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    }

    async fn create_network(&self, name: &str, driver: &str) -> Result<()> {
        let d = self.docker().await?;
        d.create_network(NetworkCreateRequest {
            name: name.to_string(),
            driver: Some(driver.to_string()).filter(|d| !d.is_empty()),
            ..Default::default()
        })
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn remove_network(&self, id: &str) -> Result<()> {
        let d = self.docker().await?;
        d.remove_network(id).await.map_err(map_err)
    }

    async fn disk_usage(&self) -> Result<DiskUsage> {
        let d = self.docker().await?;
        let r = d
            .df(None::<bollard::query_parameters::DataUsageOptions>)
            .await
            .map_err(map_err)?;
        if let Some(du) = disk_usage_from(r) {
            return Ok(du);
        }
        // Older engines (API < 1.52) answer `system df` in a shape bollard does not model.
        // Rebuild what can be known from the lists; volume sizes stay unknown there.
        let images = d
            .list_images(Some(
                ListImagesOptionsBuilder::new().shared_size(true).build(),
            ))
            .await
            .map_err(map_err)?;
        let containers = d
            .list_containers(Some(
                ListContainersOptionsBuilder::new()
                    .all(true)
                    .size(true)
                    .build(),
            ))
            .await
            .map_err(map_err)?;
        let volumes = d
            .list_volumes(None::<ListVolumesOptions>)
            .await
            .map_err(map_err)?;
        let mut du = DiskUsage::default();
        for i in &images {
            let size = (i.size - i.shared_size.max(0)).max(0) as u64;
            du.images.count += 1;
            du.images.size += size;
            if i.containers > 0 {
                du.images.active += 1;
            } else {
                du.images.reclaimable += size;
            }
        }
        for c in &containers {
            let size = c.size_rw.unwrap_or(0).max(0) as u64;
            du.containers.count += 1;
            du.containers.size += size;
            if state_from(c.state.as_ref()).is_active() {
                du.containers.active += 1;
            } else {
                du.containers.reclaimable += size;
            }
        }
        du.volumes.count = volumes.volumes.map(|v| v.len() as u64).unwrap_or(0);
        Ok(du)
    }

    async fn prune(&self, kind: PruneKind) -> Result<PruneReport> {
        let d = self.docker().await?;
        match kind {
            PruneKind::Containers => {
                let r = d
                    .prune_containers(None::<bollard::query_parameters::PruneContainersOptions>)
                    .await
                    .map_err(map_err)?;
                Ok(PruneReport {
                    deleted: r.containers_deleted.map(|v| v.len()).unwrap_or(0),
                    space_reclaimed: r.space_reclaimed.unwrap_or(0).max(0) as u64,
                })
            }
            PruneKind::Images { all } => {
                let mut filters: HashMap<&str, Vec<&str>> = HashMap::new();
                // The engine's default is dangling-only; `dangling=false` widens it to every
                // image no container uses.
                if all {
                    filters.insert("dangling", vec!["false"]);
                }
                let o = PruneImagesOptionsBuilder::new().filters(&filters).build();
                let r = d.prune_images(Some(o)).await.map_err(map_err)?;
                Ok(PruneReport {
                    deleted: r.images_deleted.map(|v| v.len()).unwrap_or(0),
                    space_reclaimed: r.space_reclaimed.unwrap_or(0).max(0) as u64,
                })
            }
            PruneKind::Volumes => {
                let r = d
                    .prune_volumes(None::<bollard::query_parameters::PruneVolumesOptions>)
                    .await
                    .map_err(map_err)?;
                Ok(PruneReport {
                    deleted: r.volumes_deleted.map(|v| v.len()).unwrap_or(0),
                    space_reclaimed: r.space_reclaimed.unwrap_or(0).max(0) as u64,
                })
            }
            PruneKind::Networks => {
                let r = d
                    .prune_networks(None::<bollard::query_parameters::PruneNetworksOptions>)
                    .await
                    .map_err(map_err)?;
                Ok(PruneReport {
                    deleted: r.networks_deleted.map(|v| v.len()).unwrap_or(0),
                    space_reclaimed: 0,
                })
            }
            PruneKind::BuildCache => {
                let r = d
                    .prune_build(None::<bollard::query_parameters::PruneBuildOptions>)
                    .await
                    .map_err(map_err)?;
                Ok(PruneReport {
                    deleted: r.caches_deleted.map(|v| v.len()).unwrap_or(0),
                    space_reclaimed: r.space_reclaimed.unwrap_or(0).max(0) as u64,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn de<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> T {
        serde_json::from_value(v).expect("fixture deserializes")
    }

    #[test]
    fn container_summary_converts() {
        let c: ContainerSummary = de(json!({
            "Id": "8dfafdbc3a40a1b2c3d4e5f60718293a4b5c6d7e8f90112233445566778899aa",
            "Names": ["/shop-db-1"],
            "Image": "postgres:16.4",
            "ImageID": "sha256:aaaa",
            "Command": "docker-entrypoint.sh postgres",
            "Created": 1_700_000_000,
            "Ports": [
                {"IP": "0.0.0.0", "PrivatePort": 5432, "PublicPort": 5432, "Type": "tcp"},
                {"IP": "::", "PrivatePort": 5432, "PublicPort": 5432, "Type": "tcp"},
                {"PrivatePort": 9000, "Type": "udp"}
            ],
            "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "db"},
            "State": "running",
            "Status": "Up 3 hours (healthy)",
            "NetworkSettings": {"Networks": {"shop_default": {}, "bridge": {}}},
            "Mounts": [
                {"Type": "volume", "Name": "shop_pgdata", "Source": "/var/lib/docker/volumes/shop_pgdata/_data",
                 "Destination": "/var/lib/postgresql/data", "Driver": "local", "Mode": "z", "RW": true, "Propagation": ""},
                {"Type": "bind", "Source": "/etc/x", "Destination": "/x", "RW": false}
            ]
        }));
        let c = container_from(c);
        assert_eq!(c.name, "shop-db-1");
        assert_eq!(c.state, ContainerState::Running);
        assert_eq!(c.project(), Some("shop"));
        assert_eq!(c.service(), Some("db"));
        assert_eq!(c.is_healthy(), Some(true));
        // The IPv6 twin of a published port is dropped.
        assert_eq!(c.ports.len(), 2);
        assert_eq!(c.ports[0].display(), "0.0.0.0:5432->5432/tcp");
        assert_eq!(c.ports[1].display(), "9000/udp");
        assert_eq!(c.ports[0].short(), "5432→5432");
        assert_eq!(c.ports[1].short(), "9000/udp");
        assert_eq!(c.networks, vec!["bridge", "shop_default"]);
        assert_eq!(c.mounts.len(), 2);
        assert_eq!(c.mounts[0].name.as_deref(), Some("shop_pgdata"));
        assert!(!c.mounts[0].read_only);
        assert!(c.mounts[1].read_only);
    }

    #[test]
    fn sparse_container_does_not_panic() {
        let c = container_from(de(json!({"Id": "abc"})));
        assert_eq!(c.id, "abc");
        assert_eq!(c.name, "");
        assert_eq!(c.state, ContainerState::Unknown);
    }

    #[test]
    fn states_map() {
        use ContainerSummaryStateEnum as S;
        assert_eq!(state_from(Some(&S::EXITED)), ContainerState::Exited);
        assert_eq!(state_from(Some(&S::STOPPED)), ContainerState::Exited);
        assert_eq!(state_from(Some(&S::PAUSED)), ContainerState::Paused);
        assert_eq!(state_from(Some(&S::EMPTY)), ContainerState::Unknown);
        assert_eq!(state_from(None), ContainerState::Unknown);
    }

    #[test]
    fn images_volumes_networks_convert() {
        let i = image_from(de(json!({
            "Id": "sha256:1111", "ParentId": "", "RepoTags": ["nginx:1.27"], "RepoDigests": [],
            "Created": 1_700_000_000, "Size": 192_000_000, "SharedSize": -1, "Labels": null, "Containers": -1
        })));
        assert_eq!(i.display_name(), "nginx:1.27");
        assert_eq!(i.size, 192_000_000);

        let v = volume_from(de(json!({
            "Name": "shop_pgdata", "Driver": "local", "Mountpoint": "/var/lib/docker/volumes/shop_pgdata/_data",
            "CreatedAt": "2025-01-02T03:04:05Z", "Labels": {"a": "b"}, "Scope": "local", "Options": null,
            "UsageData": {"Size": 4096, "RefCount": 1}
        })));
        assert_eq!(v.size, Some(4096));
        assert_eq!(v.scope, "local");
        let v = volume_from(de(json!({
            "Name": "x", "Driver": "local", "Mountpoint": "/m", "Scope": "local", "Labels": null, "Options": null,
            "UsageData": {"Size": -1, "RefCount": -1}
        })));
        assert_eq!(v.size, None);

        let n = network_from(de(json!({
            "Name": "shop_default", "Id": "abcdef", "Driver": "bridge", "Scope": "local", "Internal": false,
            "IPAM": {"Driver": "default", "Config": [{"Subnet": "172.18.0.0/16", "Gateway": "172.18.0.1"}]}
        })));
        assert_eq!(n.subnets, vec!["172.18.0.0/16"]);
        assert!(!n.is_builtin());
    }

    #[test]
    fn engine_info_detects_podman() {
        let info: SystemInfo = de(json!({
            "Name": "box", "OperatingSystem": "Fedora Linux 40", "OSType": "linux", "Architecture": "x86_64",
            "NCPU": 8, "MemTotal": 16_000_000_000i64, "Containers": 5, "ContainersRunning": 2,
            "ContainersPaused": 0, "ContainersStopped": 3, "Images": 7, "Driver": "overlay"
        }));
        let ver: SystemVersion = de(json!({
            "Version": "5.2.1", "ApiVersion": "1.41",
            "Components": [{"Name": "Podman Engine", "Version": "5.2.1", "Details": {}}]
        }));
        let e = info_from(info.clone(), ver);
        assert!(e.is_podman);
        assert_eq!(e.engine_name, "Podman Engine");
        assert_eq!(e.version, "5.2.1");
        assert_eq!(e.cpus, 8);
        assert_eq!(e.containers_running, 2);

        let ver: SystemVersion = de(json!({
            "Version": "27.3.1", "ApiVersion": "1.47",
            "Components": [{"Name": "Engine", "Version": "27.3.1"}]
        }));
        let e = info_from(info, ver);
        assert!(!e.is_podman);
        assert_eq!(e.engine_name, "Docker Engine");
        assert_eq!(e.api_version, "1.47");
    }

    fn stats_fixture() -> ContainerStatsResponse {
        de(json!({
            "read": "2025-01-01T00:00:01Z",
            "cpu_stats": {"cpu_usage": {"total_usage": 2_000_000_000u64}, "system_cpu_usage": 40_000_000_000u64, "online_cpus": 4},
            "precpu_stats": {"cpu_usage": {"total_usage": 1_000_000_000u64}, "system_cpu_usage": 36_000_000_000u64, "online_cpus": 4},
            "memory_stats": {"usage": 300_000_000u64, "limit": 1_000_000_000u64, "stats": {"inactive_file": 100_000_000u64}},
            "networks": {"eth0": {"rx_bytes": 1000, "tx_bytes": 500}, "eth1": {"rx_bytes": 24, "tx_bytes": 12}},
            "blkio_stats": {"io_service_bytes_recursive": [
                {"major": 8, "minor": 0, "op": "read", "value": 4096},
                {"major": 8, "minor": 0, "op": "Write", "value": 8192},
                {"major": 8, "minor": 0, "op": "Total", "value": 12288}
            ]},
            "pids_stats": {"current": 17}
        }))
    }

    #[test]
    fn stats_match_the_docker_cli_formula() {
        let s = stats_from(&stats_fixture());
        // (1e9 / 4e9) * 4 cpus * 100
        assert!((s.cpu_percent - 100.0).abs() < 1e-9, "{}", s.cpu_percent);
        assert_eq!(s.mem_usage, 200_000_000);
        assert_eq!(s.mem_limit, 1_000_000_000);
        assert!((s.mem_percent() - 20.0).abs() < 1e-9);
        assert_eq!((s.net_rx, s.net_tx), (1024, 512));
        assert_eq!((s.block_read, s.block_write), (4096, 8192));
        assert_eq!(s.pids, 17);
    }

    #[test]
    fn first_stats_sample_has_no_previous_reading() {
        let mut r = stats_fixture();
        r.precpu_stats = None;
        assert_eq!(stats_from(&r).cpu_percent, 0.0);
        let empty = stats_from(&ContainerStatsResponse::default());
        assert_eq!(empty, StatsSample::default());
    }

    #[test]
    fn cgroup_v1_cache_key_is_used_too() {
        let mut r = stats_fixture();
        r.memory_stats.as_mut().unwrap().stats =
            Some([("total_inactive_file".to_string(), 50_000_000u64)].into());
        assert_eq!(stats_from(&r).mem_usage, 250_000_000);
    }

    #[test]
    fn disk_usage_new_and_old_shapes() {
        let new: SystemDataUsageResponse = de(json!({
            "ImageUsage": {"ActiveCount": 2, "TotalCount": 5, "Reclaimable": 300, "TotalSize": 1000},
            "ContainerUsage": {"ActiveCount": 1, "TotalCount": 3, "Reclaimable": 10, "TotalSize": 50},
            "VolumeUsage": {"ActiveCount": 1, "TotalCount": 2, "Reclaimable": 7, "TotalSize": 99, "Items": [
                {"Name": "shop_pgdata", "UsageData": {"Size": 90, "RefCount": 1}},
                {"Name": "old", "UsageData": {"Size": -1, "RefCount": 0}}
            ]},
            "BuildCacheUsage": {"ActiveCount": 0, "TotalCount": 4, "Reclaimable": 20, "TotalSize": 20}
        }));
        let du = disk_usage_from(new).expect("new shape");
        assert_eq!(
            du.images,
            UsageRow {
                count: 5,
                active: 2,
                size: 1000,
                reclaimable: 300
            }
        );
        assert_eq!(du.volume_sizes.get("shop_pgdata"), Some(&90));
        assert!(!du.volume_sizes.contains_key("old"));
        assert_eq!(du.total(), 1000 + 50 + 99 + 20);
        assert_eq!(du.total_reclaimable(), 300 + 10 + 7 + 20);

        // The old shape has none of these keys, so every field stays empty.
        let old: SystemDataUsageResponse =
            de(json!({"LayersSize": 123, "Images": [], "Containers": []}));
        assert!(disk_usage_from(old).is_none());
    }

    #[test]
    fn pull_events_convert() {
        let e = pull_event(de(json!({
            "id": "a1b2c3", "status": "Downloading", "progressDetail": {"current": 10, "total": 100}
        })));
        assert_eq!((e.current, e.total), (10, 100));
        assert!(e.error.is_none());
        let e = pull_event(de(
            json!({"errorDetail": {"message": "pull access denied"}, "error": "x"}),
        ));
        assert_eq!(e.error.as_deref(), Some("pull access denied"));
    }

    #[test]
    fn errors_are_classified() {
        let api = map_err(bollard::errors::Error::DockerResponseServerError {
            status_code: 409,
            message: r#"{"message":"You cannot remove a running container"}"#.into(),
        });
        assert_eq!(
            api,
            EngineError::Api {
                status: 409,
                message: "You cannot remove a running container".into()
            }
        );
        assert!(!api.is_connection());
        let io = map_err(bollard::errors::Error::IOError {
            err: std::io::Error::new(std::io::ErrorKind::NotFound, "pipe missing"),
        });
        assert!(io.is_connection());
        assert!(map_err(bollard::errors::Error::RequestTimeoutError).is_connection());
    }

    #[test]
    fn bad_endpoints_fail_with_a_reason() {
        use crate::endpoint::Source;
        let e = DockerEngine::connect(&Endpoint::new(
            "x",
            "https://example.test:2376",
            Source::Custom,
        ));
        assert!(matches!(e, Err(EngineError::Other(m)) if m.contains("certificate")));
        let e = DockerEngine::connect(&Endpoint::new("x", "gopher://host", Source::Custom));
        assert!(matches!(e, Err(EngineError::Other(m)) if m.contains("unsupported")));
    }
}

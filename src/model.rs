//! Engine-neutral domain types. The UI only ever sees these, never bollard's models, so the
//! engine connection can be swapped for a fake in tests and in `--demo` mode.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const COMPOSE_PROJECT_LABEL: &str = "com.docker.compose.project";
pub const COMPOSE_SERVICE_LABEL: &str = "com.docker.compose.service";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ContainerState {
    Running,
    Paused,
    Restarting,
    Exited,
    Created,
    Removing,
    Dead,
    #[default]
    Unknown,
}

impl ContainerState {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "running" => Self::Running,
            "paused" => Self::Paused,
            "restarting" => Self::Restarting,
            "exited" => Self::Exited,
            "created" => Self::Created,
            "removing" => Self::Removing,
            "dead" => Self::Dead,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Restarting => "restarting",
            Self::Exited => "exited",
            Self::Created => "created",
            Self::Removing => "removing",
            Self::Dead => "dead",
            Self::Unknown => "unknown",
        }
    }

    /// Counts as "up" for the home page and for stats streaming.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Restarting)
    }

    pub fn can_start(self) -> bool {
        matches!(self, Self::Exited | Self::Created | Self::Dead)
    }

    pub fn can_stop(self) -> bool {
        matches!(self, Self::Running | Self::Paused | Self::Restarting)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PortMapping {
    pub ip: Option<String>,
    pub private_port: u16,
    pub public_port: Option<u16>,
    pub proto: String,
}

impl PortMapping {
    /// Compact form for narrow list columns: `8080→80`, `9000/udp` or `8080→53/udp`. The bind
    /// address is left out; [`display`](Self::display) has the full text.
    pub fn short(&self) -> String {
        let proto = if self.proto == "tcp" {
            String::new()
        } else {
            format!("/{}", self.proto)
        };
        match self.public_port {
            Some(p) => format!("{p}\u{2192}{}{proto}", self.private_port),
            None => format!("{}{proto}", self.private_port),
        }
    }

    /// `0.0.0.0:8080->80/tcp` or `5432/tcp` when the port is not published.
    pub fn display(&self) -> String {
        match self.public_port {
            Some(p) => {
                let ip = self.ip.as_deref().filter(|ip| !ip.is_empty());
                match ip {
                    Some(ip) => format!("{ip}:{p}->{}/{}", self.private_port, self.proto),
                    None => format!("{p}->{}/{}", self.private_port, self.proto),
                }
            }
            None => format!("{}/{}", self.private_port, self.proto),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MountInfo {
    pub kind: String,
    pub name: Option<String>,
    pub source: String,
    pub destination: String,
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    pub command: String,
    /// Unix seconds.
    pub created: i64,
    pub state: ContainerState,
    /// Engine's own text, e.g. "Up 3 hours (healthy)": shown as the uptime column.
    pub status: String,
    pub ports: Vec<PortMapping>,
    pub labels: BTreeMap<String, String>,
    pub mounts: Vec<MountInfo>,
    pub networks: Vec<String>,
}

impl Container {
    pub fn short_id(&self) -> &str {
        short_id(&self.id)
    }

    pub fn project(&self) -> Option<&str> {
        self.labels
            .get(COMPOSE_PROJECT_LABEL)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub fn service(&self) -> Option<&str> {
        self.labels
            .get(COMPOSE_SERVICE_LABEL)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub fn is_healthy(&self) -> Option<bool> {
        if self.status.contains("(healthy)") {
            Some(true)
        } else if self.status.contains("(unhealthy)") {
            Some(false)
        } else {
            None
        }
    }
}

/// `sha256:abcdef0123456789...` -> `abcdef012345`.
pub fn short_id(id: &str) -> &str {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    &id[..id.len().min(12)]
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Image {
    pub id: String,
    pub repo_tags: Vec<String>,
    pub repo_digests: Vec<String>,
    pub size: u64,
    pub created: i64,
}

impl Image {
    pub fn short_id(&self) -> &str {
        short_id(&self.id)
    }

    /// First tag, or `<none>` for dangling images.
    pub fn display_name(&self) -> String {
        self.repo_tags
            .iter()
            .find(|t| !t.starts_with("<none>"))
            .cloned()
            .unwrap_or_else(|| "<none>".to_string())
    }

    pub fn is_dangling(&self) -> bool {
        self.repo_tags.iter().all(|t| t.starts_with("<none>"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Volume {
    pub name: String,
    pub driver: String,
    pub mountpoint: String,
    pub created: String,
    pub scope: String,
    pub labels: BTreeMap<String, String>,
    /// From `system df`; `None` until it has been calculated.
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub internal: bool,
    pub subnets: Vec<String>,
    pub created: String,
}

impl Network {
    /// The three networks every engine creates; they cannot be removed.
    pub fn is_builtin(&self) -> bool {
        matches!(self.name.as_str(), "bridge" | "host" | "none")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EngineInfo {
    /// "Docker Engine", "Podman Engine", ...
    pub engine_name: String,
    pub version: String,
    pub api_version: String,
    pub os: String,
    pub os_type: String,
    pub arch: String,
    pub kernel: String,
    pub hostname: String,
    pub cpus: u32,
    pub mem_total: u64,
    pub storage_driver: String,
    pub root_dir: String,
    pub containers: u64,
    pub containers_running: u64,
    pub containers_paused: u64,
    pub containers_stopped: u64,
    pub images: u64,
    pub is_podman: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UsageRow {
    pub count: u64,
    pub active: u64,
    pub size: u64,
    pub reclaimable: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiskUsage {
    pub images: UsageRow,
    pub containers: UsageRow,
    pub volumes: UsageRow,
    pub build_cache: UsageRow,
    /// Per volume name -> size, to fill the volume list.
    pub volume_sizes: BTreeMap<String, u64>,
}

impl DiskUsage {
    pub fn total(&self) -> u64 {
        self.images.size + self.containers.size + self.volumes.size + self.build_cache.size
    }

    pub fn total_reclaimable(&self) -> u64 {
        self.images.reclaimable
            + self.containers.reclaimable
            + self.volumes.reclaimable
            + self.build_cache.reclaimable
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PruneReport {
    pub deleted: usize,
    pub space_reclaimed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PruneKind {
    Containers,
    /// `all = false` removes dangling images only; `true` removes every unused image.
    Images {
        all: bool,
    },
    Volumes,
    Networks,
    BuildCache,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    Pause,
    Unpause,
    Kill,
    Remove { force: bool, volumes: bool },
}

impl ContainerAction {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Pause => "pause",
            Self::Unpause => "unpause",
            Self::Kill => "kill",
            Self::Remove { .. } => "remove",
        }
    }
}

/// One stats sample with the derived values already computed.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct StatsSample {
    /// 100.0 = one full core.
    pub cpu_percent: f64,
    pub mem_usage: u64,
    pub mem_limit: u64,
    pub net_rx: u64,
    pub net_tx: u64,
    pub block_read: u64,
    pub block_write: u64,
    pub pids: u64,
}

impl StatsSample {
    pub fn mem_percent(&self) -> f64 {
        if self.mem_limit == 0 {
            0.0
        } else {
            self.mem_usage as f64 / self.mem_limit as f64 * 100.0
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LogOptions {
    pub follow: bool,
    pub timestamps: bool,
    /// Number of lines from the end; `None` = all.
    pub tail: Option<u64>,
}

/// A chunk of container output, already split on the stream (stdout/stderr) but not on lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogChunk {
    pub stderr: bool,
    pub data: Vec<u8>,
}

/// One raw layer/progress message of an image pull.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PullEvent {
    pub id: Option<String>,
    pub status: String,
    pub current: u64,
    pub total: u64,
    pub error: Option<String>,
}

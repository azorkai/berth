//! The engine seam. The UI talks to `dyn Engine`; production uses [`docker::DockerEngine`]
//! (bollard), tests and `--demo` use [`fake::FakeEngine`].

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use tokio::sync::mpsc::UnboundedSender;

use crate::model::*;

pub mod docker;
pub mod fake;

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum EngineError {
    /// The socket/pipe/host cannot be reached: the engine is not running (or the address is wrong).
    #[error("{0}")]
    Unreachable(String),
    /// The engine answered with an error status.
    #[error("{message}")]
    Api { status: u16, message: String },
    #[error("{0}")]
    Other(String),
}

impl EngineError {
    /// True when the connection itself is the problem (as opposed to a refused request).
    pub fn is_connection(&self) -> bool {
        matches!(self, Self::Unreachable(_))
    }

    pub fn other(msg: impl Into<String>) -> Self {
        Self::Other(msg.into())
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

/// Input to a running exec session.
#[derive(Debug)]
pub enum ExecInput {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Close,
}

/// An interactive process inside a container.
pub struct ExecSession {
    /// Terminal output (raw bytes, TTY mode). Ends when the process exits.
    pub output: BoxStream<'static, Result<Vec<u8>>>,
    /// Keystrokes and resize requests.
    pub input: UnboundedSender<ExecInput>,
}

#[async_trait]
pub trait Engine: Send + Sync + 'static {
    /// Engine identity and counters. Doubles as the connection check.
    async fn info(&self) -> Result<EngineInfo>;

    async fn list_containers(&self) -> Result<Vec<Container>>;
    /// The full inspect document, as JSON.
    async fn inspect_container(&self, id: &str) -> Result<serde_json::Value>;
    async fn container_action(&self, id: &str, action: ContainerAction) -> Result<()>;
    /// Live stats, one sample about every second until the container stops.
    fn stats(&self, id: &str) -> BoxStream<'static, Result<StatsSample>>;
    fn logs(&self, id: &str, opts: LogOptions) -> BoxStream<'static, Result<LogChunk>>;
    /// Starts `cmd` with a TTY of the given size.
    async fn exec(&self, id: &str, cmd: Vec<String>, cols: u16, rows: u16) -> Result<ExecSession>;

    async fn list_images(&self) -> Result<Vec<Image>>;
    fn pull_image(&self, reference: &str) -> BoxStream<'static, Result<PullEvent>>;
    async fn remove_image(&self, id: &str, force: bool) -> Result<()>;

    async fn list_volumes(&self) -> Result<Vec<Volume>>;
    async fn create_volume(&self, name: &str) -> Result<()>;
    async fn remove_volume(&self, name: &str, force: bool) -> Result<()>;

    async fn list_networks(&self) -> Result<Vec<Network>>;
    async fn create_network(&self, name: &str, driver: &str) -> Result<()>;
    async fn remove_network(&self, id: &str) -> Result<()>;

    async fn disk_usage(&self) -> Result<DiskUsage>;
    async fn prune(&self, kind: PruneKind) -> Result<PruneReport>;
}

pub type SharedEngine = Arc<dyn Engine>;

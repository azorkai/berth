//! An in-memory engine with realistic data. Used by the tests, the screenshots and
//! `berth --demo` (try the UI without any container engine installed).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use serde_json::json;
use tokio::sync::mpsc;

use super::*;
use crate::format::now_unix;

#[derive(Clone)]
struct State {
    containers: Vec<Container>,
    images: Vec<Image>,
    volumes: Vec<Volume>,
    networks: Vec<Network>,
}

pub struct FakeEngine {
    state: Arc<Mutex<State>>,
    online: AtomicBool,
    /// Pause between stream items (stats ticks, log lines, pull layers).
    tick: Duration,
    calls: AtomicU64,
    /// Every action received, in order (`"stop <id>"`), for assertions.
    pub actions: Mutex<Vec<String>>,
}

fn c(
    id: &str,
    name: &str,
    image: &str,
    state: ContainerState,
    status: &str,
    ports: &[(u16, Option<u16>)],
    project: Option<(&str, &str)>,
) -> Container {
    let mut labels = BTreeMap::new();
    if let Some((p, s)) = project {
        labels.insert(COMPOSE_PROJECT_LABEL.to_string(), p.to_string());
        labels.insert(COMPOSE_SERVICE_LABEL.to_string(), s.to_string());
    }
    Container {
        id: format!("{id}{}", "0".repeat(64 - id.len())),
        name: name.to_string(),
        image: image.to_string(),
        image_id: image_id_for(image),
        command: "docker-entrypoint.sh".into(),
        created: now_unix() - 86_400 * 2,
        state,
        status: status.to_string(),
        ports: ports
            .iter()
            .map(|(private, public)| PortMapping {
                ip: public.map(|_| "0.0.0.0".to_string()),
                private_port: *private,
                public_port: *public,
                proto: "tcp".into(),
            })
            .collect(),
        labels,
        mounts: vec![],
        networks: vec![project.map_or("bridge".to_string(), |(p, _)| format!("{p}_default"))],
    }
}

fn image_id_for(image: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in image.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    format!("sha256:{h:016x}{:048x}", h.rotate_left(17))
}

fn img(tag: &str, size_mb: u64, age_days: i64) -> Image {
    Image {
        id: image_id_for(tag),
        repo_tags: vec![tag.to_string()],
        repo_digests: vec![],
        size: size_mb * 1_000_000,
        created: now_unix() - age_days * 86_400,
    }
}

impl FakeEngine {
    /// The sample data used by screenshots and demo mode: a small compose project (web, api,
    /// db, cache) plus a few standalone containers.
    pub fn demo() -> Self {
        let mut containers = vec![
            c(
                "a1b2c3d4e5f6",
                "shop-web-1",
                "shop-web:latest",
                ContainerState::Running,
                "Up 3 hours",
                &[(3000, Some(3000))],
                Some(("shop", "web")),
            ),
            c(
                "b2c3d4e5f6a7",
                "shop-api-1",
                "shop-api:latest",
                ContainerState::Running,
                "Up 3 hours (healthy)",
                &[(8080, Some(8080))],
                Some(("shop", "api")),
            ),
            c(
                "c3d4e5f6a7b8",
                "shop-db-1",
                "postgres:16.4",
                ContainerState::Running,
                "Up 3 hours (healthy)",
                &[(5432, None)],
                Some(("shop", "db")),
            ),
            c(
                "d4e5f6a7b8c9",
                "shop-cache-1",
                "redis:7.4-alpine",
                ContainerState::Running,
                "Up 3 hours",
                &[(6379, None)],
                Some(("shop", "cache")),
            ),
            c(
                "e5f6a7b8c9d0",
                "edge-nginx",
                "nginx:1.27",
                ContainerState::Running,
                "Up 2 days",
                &[(80, Some(8081)), (443, Some(8443))],
                None,
            ),
            c(
                "f6a7b8c9d0e1",
                "mailpit",
                "axllent/mailpit:v1.20",
                ContainerState::Paused,
                "Up 5 hours (Paused)",
                &[(8025, Some(8025))],
                None,
            ),
            c(
                "07b8c9d0e1f2",
                "old-worker",
                "shop-worker:0.9",
                ContainerState::Exited,
                "Exited (137) 3 days ago",
                &[],
                Some(("legacy", "worker")),
            ),
            c(
                "18c9d0e1f2a3",
                "scratch-alpine",
                "alpine:3.20",
                ContainerState::Exited,
                "Exited (0) 6 hours ago",
                &[],
                None,
            ),
        ];
        for c in &mut containers {
            c.mounts = match c.name.as_str() {
                "shop-db-1" => vec![MountInfo {
                    kind: "volume".into(),
                    name: Some("shop_pgdata".into()),
                    source: "/var/lib/docker/volumes/shop_pgdata/_data".into(),
                    destination: "/var/lib/postgresql/data".into(),
                    read_only: false,
                }],
                "shop-cache-1" => vec![MountInfo {
                    kind: "volume".into(),
                    name: Some("shop_redis".into()),
                    source: "/var/lib/docker/volumes/shop_redis/_data".into(),
                    destination: "/data".into(),
                    read_only: false,
                }],
                _ => vec![],
            };
        }
        let images = vec![
            img("shop-web:latest", 214, 1),
            img("shop-api:latest", 187, 1),
            img("postgres:16.4", 432, 40),
            img("redis:7.4-alpine", 41, 22),
            img("nginx:1.27", 192, 18),
            img("axllent/mailpit:v1.20", 38, 60),
            img("shop-worker:0.9", 156, 120),
            img("alpine:3.20", 8, 75),
            Image {
                id: image_id_for("dangling-1"),
                repo_tags: vec!["<none>:<none>".into()],
                repo_digests: vec![],
                size: 187_000_000,
                created: now_unix() - 3 * 86_400,
            },
        ];
        let vol = |name: &str| Volume {
            name: name.into(),
            driver: "local".into(),
            mountpoint: format!("/var/lib/docker/volumes/{name}/_data"),
            created: "2026-11-28T09:14:02Z".into(),
            scope: "local".into(),
            labels: BTreeMap::new(),
            size: None,
        };
        let volumes = vec![vol("shop_pgdata"), vol("shop_redis"), vol("legacy_uploads")];
        let net = |name: &str, driver: &str, subnet: &str| Network {
            id: image_id_for(name).replace("sha256:", ""),
            name: name.into(),
            driver: driver.into(),
            scope: "local".into(),
            internal: false,
            subnets: if subnet.is_empty() {
                vec![]
            } else {
                vec![subnet.into()]
            },
            created: "2026-11-28T09:14:02Z".into(),
        };
        let networks = vec![
            net("bridge", "bridge", "172.17.0.0/16"),
            net("host", "host", ""),
            net("none", "null", ""),
            net("shop_default", "bridge", "172.20.0.0/16"),
        ];
        Self {
            state: Arc::new(Mutex::new(State {
                containers,
                images,
                volumes,
                networks,
            })),
            online: AtomicBool::new(true),
            tick: Duration::from_millis(1000),
            calls: AtomicU64::new(0),
            actions: Mutex::new(Vec::new()),
        }
    }

    /// Same data, but streams answer immediately (tests).
    pub fn fast() -> Self {
        let mut e = Self::demo();
        e.tick = Duration::from_millis(1);
        e
    }

    pub fn with_tick(mut self, tick: Duration) -> Self {
        self.tick = tick;
        self
    }

    pub fn set_online(&self, online: bool) {
        self.online.store(online, Ordering::SeqCst);
    }

    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn container_state(&self, id_prefix: &str) -> Option<ContainerState> {
        self.state
            .lock()
            .unwrap()
            .containers
            .iter()
            .find(|c| c.id.starts_with(id_prefix))
            .map(|c| c.state)
    }

    fn gate(&self) -> Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.online.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(EngineError::Unreachable(
                "the engine is not running".to_string(),
            ))
        }
    }

    fn record(&self, s: String) {
        self.actions.lock().unwrap().push(s);
    }
}

fn log_lines_for(name: &str) -> Vec<String> {
    let t = |h: u32, m: u32, s: u32| {
        format!(
            "2026-12-01T{h:02}:{m:02}:{s:02}.{:03}000000Z",
            (h * 7 + m * 3 + s) % 1000
        )
    };
    let mut v = Vec::new();
    if name.contains("db") {
        for (i, l) in [
            "PostgreSQL Database directory appears to contain a database; Skipping initialization",
            "\x1b[2m2026-12-01 10:02:11.201 UTC [1]\x1b[0m LOG:  starting PostgreSQL 16.4 (Debian 16.4-1.pgdg120+1) on x86_64-pc-linux-gnu",
            "\x1b[2m2026-12-01 10:02:11.202 UTC [1]\x1b[0m LOG:  listening on IPv4 address \"0.0.0.0\", port 5432",
            "\x1b[2m2026-12-01 10:02:11.230 UTC [29]\x1b[0m LOG:  database system was shut down at 2026-12-01 09:58:40 UTC",
            "\x1b[2m2026-12-01 10:02:11.262 UTC [1]\x1b[0m LOG:  database system is ready to accept connections",
            "\x1b[2m2026-12-01 10:14:02.918 UTC [87]\x1b[0m \x1b[33mWARNING\x1b[0m:  there is no transaction in progress",
            "\x1b[2m2026-12-01 10:31:47.004 UTC [102]\x1b[0m \x1b[31mERROR\x1b[0m:  duplicate key value violates unique constraint \"users_email_key\"",
            "\x1b[2m2026-12-01 10:31:47.004 UTC [102]\x1b[0m \x1b[31mDETAIL\x1b[0m:  Key (email)=(ada@example.com) already exists.",
            "\x1b[2m2026-12-01 10:45:00.113 UTC [27]\x1b[0m LOG:  checkpoint starting: time",
            "\x1b[2m2026-12-01 10:45:03.250 UTC [27]\x1b[0m LOG:  checkpoint complete: wrote 31 buffers (0.2%)",
        ]
        .iter()
        .enumerate()
        {
            v.push(format!("{} {}", t(10, 2 + i as u32 * 4, i as u32), l));
        }
    } else if name.contains("nginx") || name.contains("web") {
        for (i, l) in [
            "/docker-entrypoint.sh: Configuration complete; ready for start up",
            "172.17.0.1 - - [01/Dec/2026:10:02:15 +0000] \"GET / HTTP/1.1\" \x1b[32m200\x1b[0m 612 \"-\" \"Mozilla/5.0\"",
            "172.17.0.1 - - [01/Dec/2026:10:02:15 +0000] \"GET /static/app.css HTTP/1.1\" \x1b[32m200\x1b[0m 18204 \"-\" \"Mozilla/5.0\"",
            "172.17.0.1 - - [01/Dec/2026:10:02:16 +0000] \"GET /favicon.ico HTTP/1.1\" \x1b[33m404\x1b[0m 153 \"-\" \"Mozilla/5.0\"",
            "172.17.0.1 - - [01/Dec/2026:10:03:41 +0000] \"POST /api/orders HTTP/1.1\" \x1b[32m201\x1b[0m 88 \"-\" \"curl/8.9\"",
            "2026/12/01 10:07:22 \x1b[31m[error]\x1b[0m 29#29: *14 connect() failed (111: Connection refused) while connecting to upstream",
            "172.17.0.1 - - [01/Dec/2026:10:07:22 +0000] \"GET /api/health HTTP/1.1\" \x1b[31m502\x1b[0m 157 \"-\" \"kube-probe\"",
            "172.17.0.1 - - [01/Dec/2026:10:07:30 +0000] \"GET /api/health HTTP/1.1\" \x1b[32m200\x1b[0m 15 \"-\" \"kube-probe\"",
        ]
        .iter()
        .enumerate()
        {
            v.push(format!("{} {}", t(10, 2 + i as u32 * 2, i as u32 * 5), l));
        }
    } else if name.contains("cache") {
        for (i, l) in [
            "1:C 01 Dec 2026 10:02:09.001 * oO0OoO0OoO0Oo Redis is starting oO0OoO0OoO0Oo",
            "1:M 01 Dec 2026 10:02:09.003 * Running mode=standalone, port=6379.",
            "1:M 01 Dec 2026 10:02:09.004 * Ready to accept connections tcp",
            "1:M 01 Dec 2026 10:17:10.033 * 1 changes in 3600 seconds. Saving...",
            "1:M 01 Dec 2026 10:17:10.034 * Background saving started by pid 31",
            "1:M 01 Dec 2026 10:17:10.140 * Background saving terminated with success",
        ]
        .iter()
        .enumerate()
        {
            v.push(format!("{} {}", t(10, 2 + i as u32 * 3, i as u32 * 3), l));
        }
    } else {
        for (i, l) in [
            "\x1b[1;34mINFO\x1b[0m  api listening on :8080",
            "\x1b[1;34mINFO\x1b[0m  connected to postgres://db:5432/shop",
            "\x1b[1;34mINFO\x1b[0m  connected to redis://cache:6379",
            "\x1b[1;34mINFO\x1b[0m  GET /api/products 200 4ms",
            "\x1b[1;34mINFO\x1b[0m  GET /api/products/42 200 2ms",
            "\x1b[33mWARN\x1b[0m  slow query: SELECT * FROM orders WHERE user_id = $1 (212ms)",
            "\x1b[1;34mINFO\x1b[0m  POST /api/orders 201 31ms",
            "\x1b[31mERROR\x1b[0m payment provider timeout, retrying (attempt 1/3)",
            "\x1b[1;34mINFO\x1b[0m  POST /api/orders 201 1204ms",
        ]
        .iter()
        .enumerate()
        {
            v.push(format!("{} {}", t(10, 2 + i as u32 * 2, i as u32 * 4), l));
        }
    }
    v
}

fn sim(id: &str, n: u64) -> StatsSample {
    // Deterministic wobble per container.
    let seed: u64 = id.bytes().take(8).fold(7, |a, b| a * 31 + b as u64);
    let base_cpu = (seed % 17) as f64 / 2.0 + 0.5;
    let phase = n as f64 / 4.0 + (seed % 10) as f64;
    let cpu = (base_cpu + (phase.sin() + 1.0) * base_cpu * 0.6).max(0.1);
    let mem = (40 + seed % 300) * 1024 * 1024 + (phase.cos() * 6.0e6) as u64;
    StatsSample {
        cpu_percent: cpu,
        mem_usage: mem,
        mem_limit: 4 * 1024 * 1024 * 1024,
        net_rx: n * (3_000 + seed % 4000),
        net_tx: n * (1_500 + seed % 2500),
        block_read: n * 4096,
        block_write: n * 2048,
        pids: 4 + seed % 20,
    }
}

#[async_trait]
impl Engine for FakeEngine {
    async fn info(&self) -> Result<EngineInfo> {
        self.gate()?;
        let st = self.state.lock().unwrap();
        let running = st
            .containers
            .iter()
            .filter(|c| c.state == ContainerState::Running)
            .count() as u64;
        let paused = st
            .containers
            .iter()
            .filter(|c| c.state == ContainerState::Paused)
            .count() as u64;
        Ok(EngineInfo {
            engine_name: "Docker Engine - Community".into(),
            version: "28.3.3".into(),
            api_version: "1.51".into(),
            os: "Ubuntu 24.04.1 LTS".into(),
            os_type: "linux".into(),
            arch: "x86_64".into(),
            kernel: "6.6.87.2-microsoft-standard-WSL2".into(),
            hostname: "devbox".into(),
            cpus: 12,
            mem_total: 16 * 1024 * 1024 * 1024,
            storage_driver: "overlay2".into(),
            root_dir: "/var/lib/docker".into(),
            containers: st.containers.len() as u64,
            containers_running: running,
            containers_paused: paused,
            containers_stopped: st.containers.len() as u64 - running - paused,
            images: st.images.len() as u64,
            is_podman: false,
        })
    }

    async fn list_containers(&self) -> Result<Vec<Container>> {
        self.gate()?;
        Ok(self.state.lock().unwrap().containers.clone())
    }

    async fn inspect_container(&self, id: &str) -> Result<serde_json::Value> {
        self.gate()?;
        let st = self.state.lock().unwrap();
        let c = st
            .containers
            .iter()
            .find(|c| c.id.starts_with(id))
            .ok_or_else(|| EngineError::Api {
                status: 404,
                message: format!("No such container: {id}"),
            })?;
        Ok(json!({
            "Id": c.id,
            "Created": "2026-11-29T08:00:00.000000000Z",
            "Path": "docker-entrypoint.sh",
            "Args": ["postgres"],
            "State": {"Status": c.state.label(), "Running": c.state == ContainerState::Running, "Pid": 4242, "ExitCode": 0,
                      "StartedAt": "2026-12-01T07:02:08.000000000Z", "FinishedAt": "0001-01-01T00:00:00Z"},
            "Image": c.image_id,
            "Name": format!("/{}", c.name),
            "RestartCount": 0,
            "Platform": "linux",
            "HostConfig": {"NetworkMode": "bridge", "RestartPolicy": {"Name": "unless-stopped"}, "Memory": 0},
            "Config": {
                "Hostname": c.short_id(),
                "Image": c.image,
                "Env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "POSTGRES_USER=shop", "POSTGRES_DB=shop", "PGDATA=/var/lib/postgresql/data"],
                "Cmd": ["postgres"],
                "Labels": c.labels,
            },
            "Mounts": c.mounts.iter().map(|m| json!({"Type": m.kind, "Name": m.name, "Source": m.source, "Destination": m.destination, "RW": !m.read_only})).collect::<Vec<_>>(),
            "NetworkSettings": {"Networks": c.networks.iter().map(|n| (n.clone(), json!({"IPAddress": "172.20.0.3", "Gateway": "172.20.0.1", "MacAddress": "02:42:ac:14:00:03"}))).collect::<BTreeMap<_, _>>()},
        }))
    }

    async fn container_action(&self, id: &str, action: ContainerAction) -> Result<()> {
        self.gate()?;
        self.record(format!("{} {}", action.verb(), id));
        let mut st = self.state.lock().unwrap();
        let Some(pos) = st.containers.iter().position(|c| c.id.starts_with(id)) else {
            return Err(EngineError::Api {
                status: 404,
                message: format!("No such container: {id}"),
            });
        };
        let (state, status) = match action {
            ContainerAction::Start | ContainerAction::Restart | ContainerAction::Unpause => {
                (ContainerState::Running, "Up Less than a second")
            }
            ContainerAction::Stop | ContainerAction::Kill => {
                (ContainerState::Exited, "Exited (0) Less than a second ago")
            }
            ContainerAction::Pause => (ContainerState::Paused, "Up 1 second (Paused)"),
            ContainerAction::Remove { force, .. } => {
                if st.containers[pos].state.is_active() && !force {
                    return Err(EngineError::Api {
                        status: 409,
                        message: format!(
                            "cannot remove container \"{}\": container is running: stop the container before removing or force remove",
                            st.containers[pos].name
                        ),
                    });
                }
                st.containers.remove(pos);
                return Ok(());
            }
        };
        st.containers[pos].state = state;
        st.containers[pos].status = status.to_string();
        Ok(())
    }

    fn stats(&self, id: &str) -> BoxStream<'static, Result<StatsSample>> {
        let id = id.to_string();
        let tick = self.tick;
        let online = self.online.load(Ordering::SeqCst);
        if !online {
            return stream::once(async {
                Err(EngineError::Unreachable("the engine is not running".into()))
            })
            .boxed();
        }
        stream::unfold(0u64, move |n| {
            let id = id.clone();
            async move {
                tokio::time::sleep(tick).await;
                Some((Ok(sim(&id, n + 1)), n + 1))
            }
        })
        .boxed()
    }

    fn logs(&self, id: &str, opts: LogOptions) -> BoxStream<'static, Result<LogChunk>> {
        let name = {
            let st = self.state.lock().unwrap();
            st.containers
                .iter()
                .find(|c| c.id.starts_with(id))
                .map(|c| c.name.clone())
        };
        let Some(name) = name else {
            let id = id.to_string();
            return stream::once(async move {
                Err(EngineError::Api {
                    status: 404,
                    message: format!("No such container: {id}"),
                })
            })
            .boxed();
        };
        let mut lines = log_lines_for(&name);
        if let Some(t) = opts.tail {
            let keep = (t as usize).min(lines.len());
            lines = lines.split_off(lines.len() - keep);
        }
        let timestamps = opts.timestamps;
        let initial: Vec<Result<LogChunk>> = lines
            .into_iter()
            .map(|l| {
                let text = if timestamps {
                    l
                } else {
                    l.split_once(' ').map(|x| x.1.to_string()).unwrap_or(l)
                };
                Ok(LogChunk {
                    stderr: text.contains("ERROR") || text.contains("[error]"),
                    data: format!("{text}\n").into_bytes(),
                })
            })
            .collect();
        let head = stream::iter(initial);
        if !opts.follow {
            return head.boxed();
        }
        let tick = self.tick;
        let tail = stream::unfold(0u64, move |n| async move {
            tokio::time::sleep(tick).await;
            let line = format!(
                "{}INFO  heartbeat #{n}\n",
                if timestamps {
                    "2026-12-01T10:59:00.000000000Z "
                } else {
                    ""
                }
            );
            Some((
                Ok(LogChunk {
                    stderr: false,
                    data: line.into_bytes(),
                }),
                n + 1,
            ))
        });
        head.chain(tail).boxed()
    }

    async fn exec(
        &self,
        id: &str,
        _cmd: Vec<String>,
        _cols: u16,
        _rows: u16,
    ) -> Result<ExecSession> {
        self.gate()?;
        let name = {
            let st = self.state.lock().unwrap();
            st.containers
                .iter()
                .find(|c| c.id.starts_with(id))
                .map(|c| (c.name.clone(), c.state))
        };
        let Some((name, state)) = name else {
            return Err(EngineError::Api {
                status: 404,
                message: format!("No such container: {id}"),
            });
        };
        if state != ContainerState::Running {
            return Err(EngineError::Api {
                status: 409,
                message: format!("Container {name} is not running"),
            });
        }
        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<ExecInput>();
        let (out_tx, out_rx) = mpsc::unbounded_channel::<Result<Vec<u8>>>();
        let prompt = "\x1b[1;32mroot@host\x1b[0m:\x1b[1;34m/\x1b[0m# ";
        let _ = out_tx.send(Ok(prompt.to_string().into_bytes()));
        tokio::spawn(async move {
            let mut line = String::new();
            while let Some(msg) = in_rx.recv().await {
                match msg {
                    ExecInput::Close => break,
                    ExecInput::Resize { .. } => {}
                    ExecInput::Data(d) => {
                        for ch in String::from_utf8_lossy(&d).chars() {
                            match ch {
                                '\r' | '\n' => {
                                    let cmd = line.trim().to_string();
                                    line.clear();
                                    let _ = out_tx.send(Ok(b"\r\n".to_vec()));
                                    let reply = match cmd.as_str() {
                                        "" => String::new(),
                                        "exit" => {
                                            let _ = out_tx.send(Ok(b"exit\r\n".to_vec()));
                                            return;
                                        }
                                        "whoami" => "root\r\n".into(),
                                        "hostname" => format!("{}\r\n", &name),
                                        "uname -a" => "Linux host 6.6.87.2-microsoft-standard-WSL2 #1 SMP x86_64 GNU/Linux\r\n".into(),
                                        "ls" | "ls -la" => "\x1b[1;34mbin\x1b[0m  \x1b[1;34metc\x1b[0m  \x1b[1;34mhome\x1b[0m  \x1b[1;34mproc\x1b[0m  \x1b[1;34mtmp\x1b[0m  \x1b[1;34musr\x1b[0m  \x1b[1;34mvar\x1b[0m\r\n".into(),
                                        other if other.starts_with("echo ") => format!("{}\r\n", &other[5..]),
                                        other => format!("sh: 1: {other}: not found\r\n"),
                                    };
                                    if !reply.is_empty() {
                                        let _ = out_tx.send(Ok(reply.into_bytes()));
                                    }
                                    let _ = out_tx.send(Ok(prompt.as_bytes().to_vec()));
                                }
                                '\u{7f}' | '\u{8}' if line.pop().is_some() => {
                                    let _ = out_tx.send(Ok(b"\x08 \x08".to_vec()));
                                }
                                '\u{3}' => {
                                    line.clear();
                                    let _ = out_tx.send(Ok(format!("^C\r\n{prompt}").into_bytes()));
                                }
                                c if !c.is_control() => {
                                    line.push(c);
                                    let _ = out_tx.send(Ok(c.to_string().into_bytes()));
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        });
        let output = stream::unfold(
            out_rx,
            |mut rx| async move { rx.recv().await.map(|v| (v, rx)) },
        )
        .boxed();
        Ok(ExecSession {
            output,
            input: in_tx,
        })
    }

    async fn list_images(&self) -> Result<Vec<Image>> {
        self.gate()?;
        Ok(self.state.lock().unwrap().images.clone())
    }

    fn pull_image(&self, reference: &str) -> BoxStream<'static, Result<PullEvent>> {
        let reference = reference.to_string();
        let tick = self.tick;
        if reference.contains("does-not-exist") {
            return stream::iter(vec![
                Ok(PullEvent { status: format!("Pulling from library/{reference}"), ..Default::default() }),
                Err(EngineError::Api { status: 404, message: format!("pull access denied for {reference}, repository does not exist or may require 'docker login'") }),
            ])
            .boxed();
        }
        let mut events = vec![PullEvent {
            status: format!("Pulling from library/{reference}"),
            id: Some("latest".into()),
            ..Default::default()
        }];
        let layers = [
            ("a3629ac5b9f4", 3_400_000u64),
            ("7c2e1b9d44a1", 9_100_000),
            ("19f0e2c5d7b8", 21_000_000),
        ];
        for (id, _) in layers {
            events.push(PullEvent {
                id: Some(id.into()),
                status: "Pulling fs layer".into(),
                ..Default::default()
            });
        }
        for step in 1..=4u64 {
            for (id, total) in layers {
                events.push(PullEvent {
                    id: Some(id.into()),
                    status: "Downloading".into(),
                    current: total * step / 4,
                    total,
                    error: None,
                });
            }
        }
        for (id, _) in layers {
            events.push(PullEvent {
                id: Some(id.into()),
                status: "Pull complete".into(),
                ..Default::default()
            });
        }
        events.push(PullEvent {
            status:
                "Digest: sha256:0f4a5b6c7d8e9f00112233445566778899aabbccddeeff00112233445566778"
                    .into(),
            ..Default::default()
        });
        events.push(PullEvent {
            status: format!("Status: Downloaded newer image for {reference}"),
            ..Default::default()
        });
        let state = self.state.clone();
        let r2 = reference.clone();
        stream::iter(events)
            .then(move |e| async move {
                tokio::time::sleep(tick / 4).await;
                Ok(e)
            })
            .chain(stream::once(async move {
                add_pulled_image(&state, &r2);
                Ok(PullEvent {
                    status: "done".into(),
                    ..Default::default()
                })
            }))
            .boxed()
    }

    async fn remove_image(&self, id: &str, force: bool) -> Result<()> {
        self.gate()?;
        let mut st = self.state.lock().unwrap();
        let Some(pos) = st
            .images
            .iter()
            .position(|i| i.id.starts_with(id) || i.repo_tags.iter().any(|t| t == id))
        else {
            return Err(EngineError::Api {
                status: 404,
                message: format!("No such image: {id}"),
            });
        };
        let image_id = st.images[pos].id.clone();
        if !force && st.containers.iter().any(|c| c.image_id == image_id) {
            return Err(EngineError::Api {
                status: 409,
                message: format!(
                    "conflict: unable to delete {} (must be forced) - image is being used by existing containers",
                    st.images[pos].short_id()
                ),
            });
        }
        st.images.remove(pos);
        Ok(())
    }

    async fn list_volumes(&self) -> Result<Vec<Volume>> {
        self.gate()?;
        Ok(self.state.lock().unwrap().volumes.clone())
    }

    async fn create_volume(&self, name: &str) -> Result<()> {
        self.gate()?;
        let mut st = self.state.lock().unwrap();
        if st.volumes.iter().any(|v| v.name == name) {
            return Ok(());
        }
        st.volumes.push(Volume {
            name: name.into(),
            driver: "local".into(),
            mountpoint: format!("/var/lib/docker/volumes/{name}/_data"),
            created: "2026-12-01T11:00:00Z".into(),
            scope: "local".into(),
            ..Default::default()
        });
        Ok(())
    }

    async fn remove_volume(&self, name: &str, _force: bool) -> Result<()> {
        self.gate()?;
        let mut st = self.state.lock().unwrap();
        if st
            .containers
            .iter()
            .any(|c| c.mounts.iter().any(|m| m.name.as_deref() == Some(name)))
        {
            return Err(EngineError::Api {
                status: 409,
                message: format!("remove {name}: volume is in use"),
            });
        }
        let before = st.volumes.len();
        st.volumes.retain(|v| v.name != name);
        if st.volumes.len() == before {
            return Err(EngineError::Api {
                status: 404,
                message: format!("get {name}: no such volume"),
            });
        }
        Ok(())
    }

    async fn list_networks(&self) -> Result<Vec<Network>> {
        self.gate()?;
        Ok(self.state.lock().unwrap().networks.clone())
    }

    async fn create_network(&self, name: &str, driver: &str) -> Result<()> {
        self.gate()?;
        let mut st = self.state.lock().unwrap();
        if st.networks.iter().any(|n| n.name == name) {
            return Err(EngineError::Api {
                status: 409,
                message: format!("network with name {name} already exists"),
            });
        }
        st.networks.push(Network {
            id: image_id_for(name).replace("sha256:", ""),
            name: name.into(),
            driver: driver.into(),
            scope: "local".into(),
            ..Default::default()
        });
        Ok(())
    }

    async fn remove_network(&self, id: &str) -> Result<()> {
        self.gate()?;
        let mut st = self.state.lock().unwrap();
        let Some(pos) = st
            .networks
            .iter()
            .position(|n| n.id.starts_with(id) || n.name == id)
        else {
            return Err(EngineError::Api {
                status: 404,
                message: format!("network {id} not found"),
            });
        };
        if st.networks[pos].is_builtin() {
            return Err(EngineError::Api {
                status: 403,
                message: format!(
                    "{} is a pre-defined network and cannot be removed",
                    st.networks[pos].name
                ),
            });
        }
        st.networks.remove(pos);
        Ok(())
    }

    async fn disk_usage(&self) -> Result<DiskUsage> {
        self.gate()?;
        let st = self.state.lock().unwrap();
        let used: std::collections::HashSet<&str> =
            st.containers.iter().map(|c| c.image_id.as_str()).collect();
        let img_size: u64 = st.images.iter().map(|i| i.size).sum();
        let unused: u64 = st
            .images
            .iter()
            .filter(|i| !used.contains(i.id.as_str()))
            .map(|i| i.size)
            .sum();
        let mut sizes = BTreeMap::new();
        for (i, v) in st.volumes.iter().enumerate() {
            sizes.insert(
                v.name.clone(),
                [212_000_000u64, 9_000_000, 48_000_000][i % 3],
            );
        }
        let vol_total: u64 = sizes.values().sum();
        let in_use: u64 = st
            .volumes
            .iter()
            .filter(|v| {
                st.containers
                    .iter()
                    .any(|c| c.mounts.iter().any(|m| m.name.as_deref() == Some(&v.name)))
            })
            .map(|v| sizes[&v.name])
            .sum();
        Ok(DiskUsage {
            images: UsageRow {
                count: st.images.len() as u64,
                active: used.len() as u64,
                size: img_size,
                reclaimable: unused,
            },
            containers: UsageRow {
                count: st.containers.len() as u64,
                active: st.containers.iter().filter(|c| c.state.is_active()).count() as u64,
                size: 38_000_000,
                reclaimable: 12_000_000,
            },
            volumes: UsageRow {
                count: st.volumes.len() as u64,
                active: st
                    .volumes
                    .iter()
                    .filter(|v| {
                        st.containers
                            .iter()
                            .any(|c| c.mounts.iter().any(|m| m.name.as_deref() == Some(&v.name)))
                    })
                    .count() as u64,
                size: vol_total,
                reclaimable: vol_total - in_use,
            },
            build_cache: UsageRow {
                count: 14,
                active: 0,
                size: 640_000_000,
                reclaimable: 640_000_000,
            },
            volume_sizes: sizes,
        })
    }

    async fn prune(&self, kind: PruneKind) -> Result<PruneReport> {
        self.gate()?;
        let mut st = self.state.lock().unwrap();
        match kind {
            PruneKind::Containers => {
                let before = st.containers.len();
                st.containers
                    .retain(|c| c.state.is_active() || c.state == ContainerState::Paused);
                Ok(PruneReport {
                    deleted: before - st.containers.len(),
                    space_reclaimed: 12_000_000,
                })
            }
            PruneKind::Images { all } => {
                let used: std::collections::HashSet<String> =
                    st.containers.iter().map(|c| c.image_id.clone()).collect();
                let before: u64 = st.images.iter().map(|i| i.size).sum();
                let n = st.images.len();
                st.images
                    .retain(|i| used.contains(&i.id) || (!all && !i.is_dangling()));
                let after: u64 = st.images.iter().map(|i| i.size).sum();
                Ok(PruneReport {
                    deleted: n - st.images.len(),
                    space_reclaimed: before - after,
                })
            }
            PruneKind::Volumes => {
                let used: Vec<String> = st
                    .containers
                    .iter()
                    .flat_map(|c| c.mounts.iter().filter_map(|m| m.name.clone()))
                    .collect();
                let n = st.volumes.len();
                st.volumes.retain(|v| used.contains(&v.name));
                Ok(PruneReport {
                    deleted: n - st.volumes.len(),
                    space_reclaimed: 48_000_000,
                })
            }
            PruneKind::Networks => {
                let n = st.networks.len();
                let used: Vec<String> = st
                    .containers
                    .iter()
                    .flat_map(|c| c.networks.clone())
                    .collect();
                st.networks
                    .retain(|x| x.is_builtin() || used.contains(&x.name));
                Ok(PruneReport {
                    deleted: n - st.networks.len(),
                    space_reclaimed: 0,
                })
            }
            PruneKind::BuildCache => Ok(PruneReport {
                deleted: 14,
                space_reclaimed: 640_000_000,
            }),
        }
    }
}

/// Adds the pulled image once the pull stream completes.
fn add_pulled_image(state: &Mutex<State>, reference: &str) {
    let tag = if reference.contains(':') {
        reference.to_string()
    } else {
        format!("{reference}:latest")
    };
    let mut st = state.lock().unwrap();
    if !st.images.iter().any(|i| i.repo_tags.contains(&tag)) {
        st.images.push(Image {
            id: image_id_for(&tag),
            repo_tags: vec![tag],
            repo_digests: vec![],
            size: 33_500_000,
            created: now_unix(),
        });
    }
}

//! The bollard adapter against a local fake Docker API over TCP: list, inspect, stats stream,
//! multiplexed log stream, pull progress, error answers and an engine that is not there.
//! No Docker is needed or touched.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use berth::endpoint::{Endpoint, Source};
use berth::engine::docker::DockerEngine;
use berth::engine::{Engine, EngineError};
use berth::model::{ContainerState, LogOptions};
use futures_util::StreamExt;

const CONTAINERS: &str = r#"[
 {"Id":"a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90","Names":["/shop-db-1"],
  "Image":"postgres:16.4","ImageID":"sha256:abc","Command":"postgres","Created":1764000000,
  "Ports":[{"IP":"0.0.0.0","PrivatePort":5432,"PublicPort":5433,"Type":"tcp"},
           {"IP":"::","PrivatePort":5432,"PublicPort":5433,"Type":"tcp"}],
  "Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"db"},
  "State":"running","Status":"Up 3 hours (healthy)",
  "NetworkSettings":{"Networks":{"shop_default":{}}},"Mounts":[]},
 {"Id":"ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00ff00","Names":["/old-worker"],
  "Image":"shop-worker:0.9","ImageID":"sha256:def","Command":"run","Created":1763000000,
  "Ports":[],"Labels":{},"State":"exited","Status":"Exited (137) 3 days ago",
  "NetworkSettings":{"Networks":{}},"Mounts":[]}
]"#;

fn stats_doc(total: u64, system: u64, mem: u64) -> String {
    format!(
        r#"{{"read":"2026-12-01T10:00:00Z","cpu_stats":{{"cpu_usage":{{"total_usage":{total}}},"system_cpu_usage":{system},"online_cpus":2}},
"precpu_stats":{{"cpu_usage":{{"total_usage":{prev_total}}},"system_cpu_usage":{prev_system}}},
"memory_stats":{{"usage":{mem},"limit":1073741824,"stats":{{"inactive_file":1048576}}}},
"networks":{{"eth0":{{"rx_bytes":1000,"tx_bytes":2000}}}},"pids_stats":{{"current":7}},"blkio_stats":{{}}}}"#,
        prev_total = total.saturating_sub(100_000_000),
        prev_system = system.saturating_sub(1_000_000_000),
    )
    .replace('\n', "")
}

struct Req {
    method: String,
    path: String,
}

fn read_request(s: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let first = head.lines().next()?;
    let mut it = first.split_whitespace();
    let method = it.next()?.to_string();
    let target = it.next()?.to_string();
    // Drop the `/v1.45` version prefix bollard adds.
    let path = match target.strip_prefix("/v") {
        Some(rest) => rest
            .find('/')
            .map(|i| rest[i..].to_string())
            .unwrap_or(target.clone()),
        None => target,
    };
    // Requests here carry no body we care about, but drain a declared one.
    if let Some(len) = head.lines().find_map(|l| {
        l.to_ascii_lowercase()
            .strip_prefix("content-length:")
            .map(|v| v.trim().parse::<usize>().unwrap_or(0))
    }) {
        let mut body = vec![0u8; len];
        let _ = s.read_exact(&mut body);
    }
    Some(Req { method, path })
}

fn respond(s: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let r = format!(
        "HTTP/1.1 {status}\r\nApi-Version: 1.45\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(r.as_bytes());
}

fn chunk(s: &mut TcpStream, data: &[u8]) -> bool {
    let mut out = format!("{:x}\r\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    s.write_all(&out).and_then(|_| s.flush()).is_ok()
}

fn start_chunked(s: &mut TcpStream, content_type: &str) {
    let h = format!(
        "HTTP/1.1 200 OK\r\nApi-Version: 1.45\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    );
    let _ = s.write_all(h.as_bytes());
}

fn frame(stream: u8, text: &str) -> Vec<u8> {
    let mut v = vec![stream, 0, 0, 0];
    v.extend_from_slice(&(text.len() as u32).to_be_bytes());
    v.extend_from_slice(text.as_bytes());
    v
}

fn handle(mut s: TcpStream) {
    let Some(req) = read_request(&mut s) else {
        return;
    };
    let p = req.path.split('?').next().unwrap_or("").to_string();
    match (req.method.as_str(), p.as_str()) {
        (_, "/_ping") => respond(&mut s, "200 OK", "text/plain", "OK"),
        ("GET", "/version") => respond(
            &mut s,
            "200 OK",
            "application/json",
            r#"{"Version":"27.3.1","ApiVersion":"1.45","MinAPIVersion":"1.24","Os":"linux","Arch":"amd64"}"#,
        ),
        ("GET", "/info") => respond(
            &mut s,
            "200 OK",
            "application/json",
            r#"{"ID":"x","Containers":2,"ContainersRunning":1,"ContainersPaused":0,"ContainersStopped":1,"Images":3,
"Driver":"overlay2","NCPU":8,"MemTotal":16777216000,"OperatingSystem":"Ubuntu 24.04","OSType":"linux","Architecture":"x86_64",
"KernelVersion":"6.8.0","Name":"testhost","ServerVersion":"27.3.1","DockerRootDir":"/var/lib/docker"}"#,
        ),
        ("GET", "/containers/json") => respond(&mut s, "200 OK", "application/json", CONTAINERS),
        ("GET", "/containers/missing/json") => respond(
            &mut s,
            "404 Not Found",
            "application/json",
            r#"{"message":"No such container: missing"}"#,
        ),
        ("POST", "/containers/ff00/start") => respond(
            &mut s,
            "409 Conflict",
            "application/json",
            r#"{"message":"container is paused"}"#,
        ),
        ("GET", path) if path.ends_with("/stats") => {
            start_chunked(&mut s, "application/json");
            for (i, mem) in [10_485_760u64, 20_971_520, 31_457_280]
                .into_iter()
                .enumerate()
            {
                let doc = stats_doc(
                    1_000_000_000 + i as u64 * 200_000_000,
                    10_000_000_000 + i as u64 * 1_000_000_000,
                    mem,
                );
                if !chunk(&mut s, format!("{doc}\n").as_bytes()) {
                    return;
                }
                thread::sleep(Duration::from_millis(30));
            }
            let _ = s.write_all(b"0\r\n\r\n");
        }
        ("GET", path) if path.ends_with("/logs") => {
            start_chunked(&mut s, "application/vnd.docker.multiplexed-stream");
            // A line split across two frames, then stderr, then two lines in one frame.
            let mut all = Vec::new();
            all.extend(frame(1, "listening on "));
            all.extend(frame(1, "5432\n"));
            all.extend(frame(2, "ERROR: out of shared memory\n"));
            all.extend(frame(1, "checkpoint 1\ncheckpoint 2\n"));
            // Deliver in two uneven TCP chunks so a frame header can straddle the boundary.
            let cut = 11;
            chunk(&mut s, &all[..cut]);
            thread::sleep(Duration::from_millis(30));
            chunk(&mut s, &all[cut..]);
            let _ = s.write_all(b"0\r\n\r\n");
        }
        ("POST", "/images/create") => {
            start_chunked(&mut s, "application/json");
            for line in [
                r#"{"status":"Pulling from library/busybox","id":"1.36"}"#,
                r#"{"status":"Pulling fs layer","progressDetail":{},"id":"aaa111"}"#,
                r#"{"status":"Downloading","progressDetail":{"current":512,"total":2048},"id":"aaa111"}"#,
                r#"{"status":"Download complete","progressDetail":{},"id":"aaa111"}"#,
                r#"{"status":"Status: Downloaded newer image for busybox:1.36"}"#,
            ] {
                chunk(&mut s, format!("{line}\r\n").as_bytes());
                thread::sleep(Duration::from_millis(10));
            }
            let _ = s.write_all(b"0\r\n\r\n");
        }
        ("POST", "/images/create-bad") => respond(
            &mut s,
            "500 Internal Server Error",
            "application/json",
            "{}",
        ),
        _ => respond(
            &mut s,
            "404 Not Found",
            "application/json",
            &format!(
                r#"{{"message":"page not found: {} {}"}}"#,
                req.method, req.path
            ),
        ),
    }
}

/// Serves until the test ends. Returns the `tcp://` address.
fn serve() -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    thread::spawn(move || {
        for conn in listener.incoming() {
            if flag.load(Ordering::Relaxed) {
                break;
            }
            if let Ok(s) = conn {
                thread::spawn(move || handle(s));
            }
        }
    });
    (format!("tcp://{addr}"), stop)
}

fn engine(host: &str) -> DockerEngine {
    DockerEngine::connect(&Endpoint::new("test", host, Source::Custom)).expect("client")
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime")
}

#[test]
fn info_and_container_list_are_converted() {
    let (host, _stop) = serve();
    rt().block_on(async {
        let e = engine(&host);
        let info = e.info().await.expect("info");
        assert_eq!(info.version, "27.3.1");
        assert_eq!(info.cpus, 8);
        assert_eq!(info.os_type, "linux");
        assert_eq!(info.containers_running, 1);

        let list = e.list_containers().await.expect("list");
        assert_eq!(list.len(), 2);
        let db = list.iter().find(|c| c.name == "shop-db-1").expect("db");
        assert_eq!(db.state, ContainerState::Running);
        assert_eq!(db.image, "postgres:16.4");
        assert_eq!(db.project(), Some("shop"));
        assert_eq!(db.service(), Some("db"));
        assert_eq!(
            db.ports.len(),
            1,
            "the IPv6 twin of a published port is folded away"
        );
        assert_eq!(db.ports[0].display(), "0.0.0.0:5433->5432/tcp");
        assert_eq!(db.is_healthy(), Some(true));
        let old = list
            .iter()
            .find(|c| c.name == "old-worker")
            .expect("worker");
        assert_eq!(old.state, ContainerState::Exited);
    });
}

#[test]
fn api_errors_keep_the_engine_message_and_are_not_connection_errors() {
    let (host, _stop) = serve();
    rt().block_on(async {
        let e = engine(&host);
        let err = e.inspect_container("missing").await.expect_err("404");
        match &err {
            EngineError::Api { status, message } => {
                assert_eq!(*status, 404);
                assert_eq!(message, "No such container: missing");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!err.is_connection());

        let err = e
            .container_action("ff00", berth::model::ContainerAction::Start)
            .await
            .expect_err("409");
        assert!(matches!(&err, EngineError::Api { status: 409, message } if message == "container is paused"));
    });
}

#[test]
fn stats_stream_yields_samples_with_the_cli_formulas() {
    let (host, _stop) = serve();
    rt().block_on(async {
        let e = engine(&host);
        let mut s = e.stats("a1b2c3d4e5f6");
        let mut samples = Vec::new();
        while let Some(item) = s.next().await {
            samples.push(item.expect("sample"));
        }
        assert_eq!(samples.len(), 3);
        // (delta container 100ms-of-ns / delta system 1s) * 2 cpus * 100 = 20%
        assert!(
            (samples[0].cpu_percent - 20.0).abs() < 0.5,
            "cpu {}",
            samples[0].cpu_percent
        );
        // usage minus inactive_file (1 MiB)
        assert_eq!(samples[0].mem_usage, 10_485_760 - 1_048_576);
        assert_eq!(samples[2].mem_usage, 31_457_280 - 1_048_576);
        assert_eq!(samples[0].mem_limit, 1_073_741_824);
        assert_eq!(samples[0].net_rx, 1000);
        assert_eq!(samples[0].net_tx, 2000);
        assert_eq!(samples[0].pids, 7);
    });
}

#[test]
fn log_stream_demultiplexes_stdout_and_stderr() {
    let (host, _stop) = serve();
    rt().block_on(async {
        let e = engine(&host);
        let mut s = e.logs(
            "a1b2c3d4e5f6",
            LogOptions {
                follow: false,
                timestamps: false,
                tail: Some(100),
            },
        );
        let mut out = String::new();
        let mut err = String::new();
        while let Some(item) = s.next().await {
            let c = item.expect("chunk");
            let text = String::from_utf8_lossy(&c.data).to_string();
            if c.stderr {
                err.push_str(&text);
            } else {
                out.push_str(&text);
            }
        }
        assert_eq!(out, "listening on 5432\ncheckpoint 1\ncheckpoint 2\n");
        assert_eq!(err, "ERROR: out of shared memory\n");
    });
}

#[test]
fn pull_stream_reports_layer_progress() {
    let (host, _stop) = serve();
    rt().block_on(async {
        let e = engine(&host);
        let mut s = e.pull_image("busybox:1.36");
        let mut events = Vec::new();
        while let Some(item) = s.next().await {
            events.push(item.expect("event"));
        }
        assert_eq!(events.len(), 5);
        let dl = events
            .iter()
            .find(|e| e.status == "Downloading")
            .expect("downloading");
        assert_eq!(dl.id.as_deref(), Some("aaa111"));
        assert_eq!((dl.current, dl.total), (512, 2048));
        assert!(
            events
                .last()
                .expect("last")
                .status
                .starts_with("Status: Downloaded")
        );
    });
}

#[test]
fn engine_that_is_not_there_is_a_connection_error() {
    // Bind and drop to get a port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port();
    rt().block_on(async {
        let e = engine(&format!("tcp://127.0.0.1:{port}"));
        let err = e.info().await.expect_err("refused");
        assert!(err.is_connection(), "got {err:?}");
        let err = e.list_containers().await.expect_err("refused");
        assert!(err.is_connection(), "got {err:?}");
    });
}

#[test]
fn endpoints_with_a_bad_scheme_are_rejected_without_panicking() {
    let r = DockerEngine::connect(&Endpoint::new("x", "gopher://example", Source::Custom));
    assert!(r.is_err());
}

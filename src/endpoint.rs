//! Finding engines to connect to: well-known sockets and pipes, `DOCKER_HOST`, and Docker
//! contexts from `~/.docker/contexts`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsFiles {
    pub ca: Option<PathBuf>,
    pub cert: PathBuf,
    pub key: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// A well-known socket or pipe.
    Default,
    /// `DOCKER_HOST` in the environment.
    Env,
    /// A Docker context (`docker context ls`).
    Context,
    /// Added by the user in berth.
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    pub label: String,
    /// `npipe:////./pipe/docker_engine`, `unix:///var/run/docker.sock`, `tcp://host:2376`,
    /// `https://...` or `ssh://user@host`.
    pub host: String,
    pub tls: Option<TlsFiles>,
    pub source: Source,
}

impl Endpoint {
    pub fn new(label: &str, host: &str, source: Source) -> Self {
        Self {
            label: label.to_string(),
            host: normalize_host(host),
            tls: None,
            source,
        }
    }

    /// Stable key used to remember the last selection.
    pub fn key(&self) -> &str {
        &self.host
    }

    pub fn scheme(&self) -> &str {
        self.host.split("://").next().unwrap_or("")
    }

    pub fn is_local(&self) -> bool {
        matches!(self.scheme(), "npipe" | "unix")
    }

    /// Short text for the engine switcher: `named pipe`, `unix socket`, `tcp+tls`, ...
    pub fn kind_label(&self) -> &'static str {
        match (self.scheme(), self.tls.is_some()) {
            ("npipe", _) => "named pipe",
            ("unix", _) => "unix socket",
            ("tcp" | "http", false) => "tcp",
            ("tcp" | "http", true) | ("https", _) => "tcp + tls",
            ("ssh", _) => "ssh",
            _ => "custom",
        }
    }
}

/// Accepts what people type: `//./pipe/docker_engine`, `\\.\pipe\x`, `/var/run/docker.sock`,
/// `host:2375`, and returns a URI with a scheme.
pub fn normalize_host(input: &str) -> String {
    let s = input.trim();
    if s.contains("://") {
        // `npipe://./pipe/x` is the common short form of `npipe:////./pipe/x`.
        if let Some(rest) = s.strip_prefix("npipe://") {
            let rest = rest.replace('\\', "/");
            let rest = rest.trim_start_matches('/');
            return format!("npipe:////./{}", rest.trim_start_matches("./"));
        }
        return s.to_string();
    }
    let slashed = s.replace('\\', "/");
    if slashed.starts_with("//./pipe/") || slashed.starts_with("//./PIPE/") {
        return format!("npipe://{slashed}");
    }
    if slashed.starts_with('/') {
        return format!("unix://{slashed}");
    }
    format!("tcp://{s}")
}

/// Everything discovery reads from the machine, so it can be tested without touching it.
#[derive(Clone, Debug, Default)]
pub struct DiscoveryEnv {
    pub vars: BTreeMap<String, String>,
    pub home: Option<PathBuf>,
    pub windows: bool,
    /// Used on unix to keep only sockets that exist.
    pub check_exists: bool,
}

impl DiscoveryEnv {
    pub fn current() -> Self {
        Self {
            vars: std::env::vars().collect(),
            home: directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()),
            windows: cfg!(windows),
            check_exists: true,
        }
    }

    fn var(&self, k: &str) -> Option<&str> {
        self.vars
            .get(k)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn docker_config_dir(&self) -> Option<PathBuf> {
        self.var("DOCKER_CONFIG")
            .map(PathBuf::from)
            .or_else(|| self.home.as_ref().map(|h| h.join(".docker")))
    }
}

/// All engines worth showing, in priority order, without duplicates by `host`.
pub fn discover(env: &DiscoveryEnv) -> Vec<Endpoint> {
    let mut out: Vec<Endpoint> = Vec::new();
    let mut add = |e: Endpoint| {
        if !out.iter().any(|o| o.host == e.host) {
            out.push(e);
        }
    };

    if let Some(h) = env.var("DOCKER_HOST") {
        let mut e = Endpoint::new("DOCKER_HOST", h, Source::Env);
        if let Some(dir) = env.var("DOCKER_CERT_PATH") {
            let dir = PathBuf::from(dir);
            let tls_verify = env.var("DOCKER_TLS_VERIFY").is_some();
            if tls_verify || dir.join("cert.pem").exists() {
                e.tls = tls_from_dir(&dir);
            }
        }
        add(e);
    }

    // The CLI's selected context first, then the rest.
    let contexts = list_contexts(env);
    let current = current_context(env);
    if let Some(cur) = &current
        && let Some(c) = contexts.iter().find(|c| &c.label == cur)
    {
        add(c.clone());
    }

    if env.windows {
        add(Endpoint::new(
            "Docker Engine",
            "npipe:////./pipe/docker_engine",
            Source::Default,
        ));
        add(Endpoint::new(
            "Docker Desktop",
            "npipe:////./pipe/dockerDesktopLinuxEngine",
            Source::Default,
        ));
        add(Endpoint::new(
            "Podman machine",
            "npipe:////./pipe/podman-machine-default",
            Source::Default,
        ));
    } else {
        let home = env.home.clone().unwrap_or_default();
        let runtime = env.var("XDG_RUNTIME_DIR").map(PathBuf::from);
        let mut socks: Vec<(String, PathBuf)> = vec![(
            "Docker Engine".into(),
            PathBuf::from("/var/run/docker.sock"),
        )];
        if let Some(r) = &runtime {
            socks.push(("Docker (rootless)".into(), r.join("docker.sock")));
            socks.push(("Podman (rootless)".into(), r.join("podman/podman.sock")));
        }
        socks.push(("Podman".into(), PathBuf::from("/run/podman/podman.sock")));
        socks.push((
            "Docker Desktop".into(),
            home.join(".docker/run/docker.sock"),
        ));
        socks.push(("Colima".into(), home.join(".colima/default/docker.sock")));
        socks.push(("Rancher Desktop".into(), home.join(".rd/docker.sock")));
        socks.push(("OrbStack".into(), home.join(".orbstack/run/docker.sock")));
        socks.push((
            "Podman machine".into(),
            home.join(".local/share/containers/podman/machine/podman.sock"),
        ));
        for (label, path) in socks {
            if env.check_exists && !path.exists() {
                continue;
            }
            add(Endpoint::new(
                &label,
                &format!("unix://{}", path.to_string_lossy().replace('\\', "/")),
                Source::Default,
            ));
        }
        // Always offer the standard socket, even when it is missing, so the "engine is not
        // running" screen has something to retry.
        add(Endpoint::new(
            "Docker Engine",
            "unix:///var/run/docker.sock",
            Source::Default,
        ));
    }

    for c in contexts {
        add(c);
    }
    out
}

/// The CLI's selected context name, if it is not `default`.
pub fn current_context(env: &DiscoveryEnv) -> Option<String> {
    if let Some(c) = env.var("DOCKER_CONTEXT") {
        return (c != "default").then(|| c.to_string());
    }
    let cfg = env.docker_config_dir()?.join("config.json");
    let text = std::fs::read_to_string(cfg).ok()?;
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let c = v.get("currentContext")?.as_str()?.to_string();
    (!c.is_empty() && c != "default").then_some(c)
}

#[derive(Deserialize)]
struct ContextMeta {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Endpoints", default)]
    endpoints: BTreeMap<String, ContextEndpoint>,
}

#[derive(Deserialize)]
struct ContextEndpoint {
    #[serde(rename = "Host", default)]
    host: String,
    #[serde(rename = "SkipTLSVerify", default)]
    _skip_tls_verify: bool,
}

/// Docker contexts stored under `<config>/contexts/meta/<sha256 of name>/meta.json`, with TLS
/// material under `contexts/tls/<same sha>/docker/`.
pub fn list_contexts(env: &DiscoveryEnv) -> Vec<Endpoint> {
    let Some(base) = env.docker_config_dir() else {
        return Vec::new();
    };
    let meta_dir = base.join("contexts").join("meta");
    let Ok(rd) = std::fs::read_dir(&meta_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let dir = entry.path();
        let Ok(text) = std::fs::read_to_string(dir.join("meta.json")) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<ContextMeta>(text.trim_start_matches('\u{feff}'))
        else {
            continue;
        };
        let Some(ep) = meta.endpoints.get("docker") else {
            continue;
        };
        if ep.host.is_empty() {
            continue;
        }
        let mut e = Endpoint::new(&meta.name, &ep.host, Source::Context);
        if let Some(sha) = dir.file_name() {
            let tls_dir = base.join("contexts").join("tls").join(sha).join("docker");
            if tls_dir.is_dir() {
                e.tls = tls_from_dir(&tls_dir);
            }
        }
        out.push(e);
    }
    out.sort_by(|a, b| a.label.cmp(&b.label));
    out
}

fn tls_from_dir(dir: &Path) -> Option<TlsFiles> {
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    let ca = dir.join("ca.pem");
    (cert.exists() && key.exists()).then(|| TlsFiles {
        ca: ca.exists().then_some(ca),
        cert,
        key,
    })
}

/// What to tell the user when the engine cannot be reached, depending on the endpoint.
pub fn start_hint(ep: &Endpoint, windows: bool, mac: bool) -> Vec<String> {
    let mut v = Vec::new();
    match ep.scheme() {
        "npipe" => {
            if ep.host.contains("podman") {
                v.push("Start the Podman machine: `podman machine start`.".to_string());
            } else {
                v.push(
                    "Start Docker Engine inside WSL2 (`sudo service docker start`) or start Docker Desktop."
                        .to_string(),
                );
                v.push(
                    "If Docker runs in WSL2, expose it to Windows with a `docker context` over tcp or npipe."
                        .to_string(),
                );
            }
        }
        "unix" => {
            if mac {
                v.push("Start Colima (`colima start`), OrbStack or Docker Desktop.".to_string());
            } else {
                v.push(
                    "Start the daemon: `sudo systemctl start docker` (or `systemctl --user start docker` for rootless)."
                        .to_string(),
                );
            }
            v.push("Podman: `systemctl --user start podman.socket`.".to_string());
            v.push(
                "Permission denied? Add your user to the `docker` group and log in again."
                    .to_string(),
            );
        }
        "tcp" | "http" | "https" => {
            v.push(
                "Check that the remote engine listens on that address and port, and that no firewall blocks it."
                    .to_string(),
            );
        }
        "ssh" => {
            v.push(
                "Check that `ssh <host> docker version` works from a terminal without a password prompt."
                    .to_string(),
            );
        }
        _ => {}
    }
    let _ = windows;
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("berth-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_context(home: &Path, sha: &str, name: &str, host: &str, tls: bool) {
        let meta = home.join(".docker/contexts/meta").join(sha);
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(
            meta.join("meta.json"),
            format!(
                r#"{{"Name":"{name}","Metadata":{{"Description":"x"}},"Endpoints":{{"docker":{{"Host":"{host}","SkipTLSVerify":false}}}}}}"#
            ),
        )
        .unwrap();
        if tls {
            let t = home.join(".docker/contexts/tls").join(sha).join("docker");
            std::fs::create_dir_all(&t).unwrap();
            for f in ["ca.pem", "cert.pem", "key.pem"] {
                std::fs::write(t.join(f), "x").unwrap();
            }
        }
    }

    #[test]
    fn host_normalization() {
        assert_eq!(
            normalize_host("//./pipe/docker_engine"),
            "npipe:////./pipe/docker_engine"
        );
        assert_eq!(
            normalize_host(r"\\.\pipe\docker_engine"),
            "npipe:////./pipe/docker_engine"
        );
        assert_eq!(
            normalize_host("npipe:////./pipe/docker_engine"),
            "npipe:////./pipe/docker_engine"
        );
        assert_eq!(
            normalize_host("npipe://./pipe/podman-machine-default"),
            "npipe:////./pipe/podman-machine-default"
        );
        assert_eq!(
            normalize_host("/var/run/docker.sock"),
            "unix:///var/run/docker.sock"
        );
        assert_eq!(normalize_host("10.0.0.5:2375"), "tcp://10.0.0.5:2375");
        assert_eq!(normalize_host(" ssh://me@box "), "ssh://me@box");
    }

    #[test]
    fn kinds() {
        let e = Endpoint::new("a", "npipe:////./pipe/docker_engine", Source::Default);
        assert!(e.is_local());
        assert_eq!(e.kind_label(), "named pipe");
        let e = Endpoint::new("a", "tcp://h:2375", Source::Custom);
        assert!(!e.is_local());
        assert_eq!(e.kind_label(), "tcp");
        assert_eq!(e.key(), "tcp://h:2375");
    }

    #[test]
    fn windows_defaults_and_env_first() {
        let mut env = DiscoveryEnv {
            windows: true,
            home: Some(temp_home("win")),
            ..Default::default()
        };
        env.vars
            .insert("DOCKER_HOST".into(), "tcp://192.168.1.9:2375".into());
        let eps = discover(&env);
        assert_eq!(eps[0].source, Source::Env);
        assert_eq!(eps[0].host, "tcp://192.168.1.9:2375");
        assert!(
            eps.iter()
                .any(|e| e.host == "npipe:////./pipe/docker_engine")
        );
        assert!(
            eps.iter()
                .any(|e| e.host == "npipe:////./pipe/podman-machine-default")
        );
    }

    #[test]
    fn contexts_are_read_with_tls_and_current_goes_first() {
        let home = temp_home("ctx");
        write_context(
            &home,
            "aaa",
            "desktop-linux",
            "npipe:////./pipe/dockerDesktopLinuxEngine",
            false,
        );
        write_context(&home, "bbb", "prod", "tcp://prod.example.com:2376", true);
        std::fs::write(
            home.join(".docker/config.json"),
            r#"{"auths":{},"currentContext":"prod"}"#,
        )
        .unwrap();
        let env = DiscoveryEnv {
            windows: true,
            home: Some(home),
            ..Default::default()
        };
        let ctxs = list_contexts(&env);
        assert_eq!(ctxs.len(), 2);
        let prod = ctxs.iter().find(|c| c.label == "prod").unwrap();
        assert_eq!(prod.source, Source::Context);
        let tls = prod.tls.as_ref().expect("tls files found");
        assert!(tls.ca.is_some());
        assert!(tls.cert.ends_with("cert.pem"));
        assert_eq!(current_context(&env).as_deref(), Some("prod"));
        let eps = discover(&env);
        assert_eq!(eps[0].label, "prod");
        // The Desktop context is still listed once, even though its pipe is also a default.
        assert_eq!(
            eps.iter()
                .filter(|e| e.host == "npipe:////./pipe/dockerDesktopLinuxEngine")
                .count(),
            1
        );
    }

    #[test]
    fn docker_context_env_overrides_config() {
        let home = temp_home("ctxenv");
        std::fs::create_dir_all(home.join(".docker")).unwrap();
        std::fs::write(
            home.join(".docker/config.json"),
            r#"{"currentContext":"a"}"#,
        )
        .unwrap();
        let mut env = DiscoveryEnv {
            home: Some(home),
            ..Default::default()
        };
        assert_eq!(current_context(&env).as_deref(), Some("a"));
        env.vars.insert("DOCKER_CONTEXT".into(), "b".into());
        assert_eq!(current_context(&env).as_deref(), Some("b"));
        env.vars.insert("DOCKER_CONTEXT".into(), "default".into());
        assert_eq!(current_context(&env), None);
    }

    #[test]
    fn broken_context_files_are_skipped() {
        let home = temp_home("broken");
        let meta = home.join(".docker/contexts/meta/zzz");
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(meta.join("meta.json"), "{not json").unwrap();
        let env = DiscoveryEnv {
            home: Some(home),
            ..Default::default()
        };
        assert!(list_contexts(&env).is_empty());
    }

    #[test]
    fn unix_always_offers_the_standard_socket() {
        let env = DiscoveryEnv {
            windows: false,
            home: Some(temp_home("unix")),
            check_exists: true,
            ..Default::default()
        };
        let eps = discover(&env);
        assert!(eps.iter().any(|e| e.host == "unix:///var/run/docker.sock"));
    }

    #[test]
    fn hints_depend_on_endpoint() {
        let pipe = Endpoint::new("a", "npipe:////./pipe/docker_engine", Source::Default);
        assert!(
            start_hint(&pipe, true, false)
                .iter()
                .any(|h| h.contains("WSL2"))
        );
        let pm = Endpoint::new(
            "a",
            "npipe:////./pipe/podman-machine-default",
            Source::Default,
        );
        assert!(start_hint(&pm, true, false)[0].contains("podman machine start"));
        let tcp = Endpoint::new("a", "tcp://h:1", Source::Custom);
        assert!(start_hint(&tcp, false, false)[0].contains("remote engine"));
    }
}

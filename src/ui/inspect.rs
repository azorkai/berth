//! Turns the raw `docker inspect` document into the tables the Inspect tab shows. Pure, so it
//! is unit-tested without a window.

use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MountRow {
    pub kind: String,
    pub source: String,
    pub destination: String,
    pub mode: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetRow {
    pub name: String,
    pub ip: String,
    pub gateway: String,
    pub mac: String,
    pub aliases: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inspect {
    /// Key facts for the overview card.
    pub facts: Vec<(String, String)>,
    pub env: Vec<(String, String)>,
    pub mounts: Vec<MountRow>,
    pub networks: Vec<NetRow>,
    pub labels: Vec<(String, String)>,
    /// `80/tcp` -> `0.0.0.0:8080`
    pub ports: Vec<(String, String)>,
    pub pretty: String,
}

fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for p in path {
        cur = cur.get(*p)?;
    }
    cur.as_str().filter(|s| !s.is_empty())
}

fn n(v: &Value, path: &[&str]) -> Option<i64> {
    let mut cur = v;
    for p in path {
        cur = cur.get(*p)?;
    }
    cur.as_i64()
}

fn join(v: Option<&Value>) -> String {
    v.and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

pub fn parse(v: &Value) -> Inspect {
    let mut out = Inspect {
        pretty: serde_json::to_string_pretty(v).unwrap_or_default(),
        ..Default::default()
    };

    let mut fact = |k: &str, val: Option<String>| {
        if let Some(val) = val.filter(|v| !v.is_empty()) {
            out.facts.push((k.to_string(), val));
        }
    };
    fact("Image", s(v, &["Config", "Image"]).map(String::from));
    let entry = join(v.pointer("/Config/Entrypoint"));
    let cmd = join(v.pointer("/Config/Cmd"));
    fact("Entrypoint", Some(entry));
    fact("Command", Some(cmd));
    fact(
        "Working dir",
        s(v, &["Config", "WorkingDir"]).map(String::from),
    );
    fact("User", s(v, &["Config", "User"]).map(String::from));
    fact("Hostname", s(v, &["Config", "Hostname"]).map(String::from));
    fact("Platform", s(v, &["Platform"]).map(String::from));
    fact(
        "Restart policy",
        s(v, &["HostConfig", "RestartPolicy", "Name"]).map(String::from),
    );
    fact(
        "Started",
        s(v, &["State", "StartedAt"])
            .filter(|t| !t.starts_with("0001"))
            .map(String::from),
    );
    fact(
        "Finished",
        s(v, &["State", "FinishedAt"])
            .filter(|t| !t.starts_with("0001"))
            .map(String::from),
    );
    if v.pointer("/State/Running") != Some(&Value::Bool(true)) {
        fact(
            "Exit code",
            n(v, &["State", "ExitCode"]).map(|c| c.to_string()),
        );
    }
    fact(
        "Health",
        s(v, &["State", "Health", "Status"]).map(String::from),
    );
    fact(
        "Restarts",
        n(v, &["RestartCount"])
            .filter(|c| *c > 0)
            .map(|c| c.to_string()),
    );
    fact(
        "OOM killed",
        (v.pointer("/State/OOMKilled") == Some(&Value::Bool(true))).then(|| "yes".to_string()),
    );
    fact("Error", s(v, &["State", "Error"]).map(String::from));

    if let Some(env) = v.pointer("/Config/Env").and_then(|e| e.as_array()) {
        for e in env.iter().filter_map(|e| e.as_str()) {
            match e.split_once('=') {
                Some((k, val)) => out.env.push((k.to_string(), val.to_string())),
                None => out.env.push((e.to_string(), String::new())),
            }
        }
        out.env.sort_by(|a, b| a.0.cmp(&b.0));
    }

    if let Some(m) = v.get("Mounts").and_then(|m| m.as_array()) {
        for m in m {
            let rw = m.get("RW").and_then(|r| r.as_bool()).unwrap_or(true);
            let mode = m.get("Mode").and_then(|x| x.as_str()).unwrap_or("");
            out.mounts.push(MountRow {
                kind: m
                    .get("Type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                source: m
                    .get("Name")
                    .and_then(|x| x.as_str())
                    .filter(|n| !n.is_empty())
                    .or_else(|| m.get("Source").and_then(|x| x.as_str()))
                    .unwrap_or("")
                    .to_string(),
                destination: m
                    .get("Destination")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                mode: match (rw, mode.is_empty()) {
                    (true, true) => "rw".to_string(),
                    (true, false) => format!("rw, {mode}"),
                    (false, true) => "ro".to_string(),
                    (false, false) => format!("ro, {mode}"),
                },
            });
        }
    }

    if let Some(nets) = v
        .pointer("/NetworkSettings/Networks")
        .and_then(|n| n.as_object())
    {
        for (name, n) in nets {
            let aliases = n
                .get("Aliases")
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            out.networks.push(NetRow {
                name: name.clone(),
                ip: n
                    .get("IPAddress")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                gateway: n
                    .get("Gateway")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                mac: n
                    .get("MacAddress")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                aliases,
            });
        }
        out.networks.sort_by(|a, b| a.name.cmp(&b.name));
    }

    if let Some(labels) = v.pointer("/Config/Labels").and_then(|l| l.as_object()) {
        for (k, val) in labels {
            out.labels
                .push((k.clone(), val.as_str().unwrap_or_default().to_string()));
        }
        out.labels.sort_by(|a, b| a.0.cmp(&b.0));
    }

    if let Some(ports) = v
        .pointer("/NetworkSettings/Ports")
        .and_then(|p| p.as_object())
    {
        for (port, binds) in ports {
            let bound = binds
                .as_array()
                .map(|b| {
                    b.iter()
                        .filter_map(|b| {
                            let ip = b.get("HostIp").and_then(|x| x.as_str()).unwrap_or("");
                            let hp = b.get("HostPort").and_then(|x| x.as_str())?;
                            Some(if ip.is_empty() {
                                hp.to_string()
                            } else {
                                format!("{ip}:{hp}")
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut bound = bound;
            bound.dedup();
            out.ports.push((
                port.clone(),
                if bound.is_empty() {
                    "not published".to_string()
                } else {
                    bound.join(", ")
                },
            ));
        }
        out.ports.sort_by(|a, b| a.0.cmp(&b.0));
    }
    out
}

/// Rows whose key or value contains `query` (case-insensitive). An empty query keeps all.
pub fn filter_pairs<'a>(pairs: &'a [(String, String)], query: &str) -> Vec<&'a (String, String)> {
    let q = query.trim().to_lowercase();
    pairs
        .iter()
        .filter(|(k, v)| {
            q.is_empty() || k.to_lowercase().contains(&q) || v.to_lowercase().contains(&q)
        })
        .collect()
}

/// Lines of pretty JSON containing `query` (all lines when empty), with their line numbers.
pub fn filter_lines<'a>(pretty: &'a str, query: &str) -> Vec<(usize, &'a str)> {
    let q = query.trim().to_lowercase();
    pretty
        .lines()
        .enumerate()
        .filter(|(_, l)| q.is_empty() || l.to_lowercase().contains(&q))
        .map(|(i, l)| (i + 1, l))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Value {
        json!({
            "Id": "abc", "Name": "/shop-db-1", "RestartCount": 2, "Platform": "linux",
            "State": {"Running": false, "ExitCode": 137, "StartedAt": "2025-01-01T00:00:00Z",
                      "FinishedAt": "0001-01-01T00:00:00Z", "OOMKilled": true},
            "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}},
            "Config": {
                "Image": "postgres:16.4", "Cmd": ["postgres", "-c", "fsync=off"], "Entrypoint": ["docker-entrypoint.sh"],
                "Env": ["POSTGRES_PASSWORD=secret", "A=1", "NOEQUALS"],
                "Labels": {"b": "2", "a": "1"}
            },
            "Mounts": [
                {"Type": "volume", "Name": "shop_pgdata", "Source": "/x", "Destination": "/data", "RW": true, "Mode": "z"},
                {"Type": "bind", "Source": "/etc", "Destination": "/e", "RW": false, "Mode": ""}
            ],
            "NetworkSettings": {
                "Networks": {"z_net": {"IPAddress": "10.0.0.2", "Gateway": "10.0.0.1", "MacAddress": "aa", "Aliases": ["db", "pg"]},
                             "a_net": {"IPAddress": "10.1.0.2"}},
                "Ports": {"5432/tcp": [{"HostIp": "0.0.0.0", "HostPort": "5432"}, {"HostIp": "::", "HostPort": "5432"}], "9/udp": null}
            }
        })
    }

    #[test]
    fn extracts_every_section() {
        let i = parse(&doc());
        assert_eq!(i.env[0], ("A".into(), "1".into()));
        assert_eq!(i.env[1].0, "NOEQUALS");
        assert_eq!(i.env[2], ("POSTGRES_PASSWORD".into(), "secret".into()));
        assert_eq!(i.labels[0].0, "a");
        assert_eq!(i.networks[0].name, "a_net");
        assert_eq!(i.networks[1].aliases, "db, pg");
        assert_eq!(i.mounts[0].source, "shop_pgdata");
        assert_eq!(i.mounts[0].mode, "rw, z");
        assert_eq!(i.mounts[1].mode, "ro");
        assert_eq!(
            i.ports[0],
            ("5432/tcp".into(), "0.0.0.0:5432, :::5432".into())
        );
        assert_eq!(i.ports[1], ("9/udp".into(), "not published".into()));
        let fact = |k: &str| {
            i.facts
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(fact("Image"), Some("postgres:16.4"));
        assert_eq!(fact("Command"), Some("postgres -c fsync=off"));
        assert_eq!(fact("Exit code"), Some("137"));
        assert_eq!(fact("Restarts"), Some("2"));
        assert_eq!(fact("OOM killed"), Some("yes"));
        assert_eq!(fact("Restart policy"), Some("unless-stopped"));
        // The zero time Docker prints for "never finished" is not shown.
        assert_eq!(fact("Finished"), None);
    }

    #[test]
    fn empty_and_odd_documents_do_not_panic() {
        let i = parse(&json!({}));
        assert!(i.env.is_empty() && i.mounts.is_empty() && i.facts.is_empty());
        let i = parse(
            &json!({"Config": {"Env": null, "Labels": null}, "NetworkSettings": {"Networks": null}}),
        );
        assert!(i.env.is_empty());
        let i = parse(&json!("not an object"));
        assert!(i.networks.is_empty());
    }

    #[test]
    fn searching_filters_keys_and_values() {
        let i = parse(&doc());
        assert_eq!(filter_pairs(&i.env, "pass").len(), 1);
        assert_eq!(filter_pairs(&i.env, "SECRET").len(), 1);
        assert_eq!(filter_pairs(&i.env, "").len(), 3);
        assert_eq!(filter_pairs(&i.env, "zzz").len(), 0);
        let lines = filter_lines(&i.pretty, "shop_pgdata");
        assert!(
            !lines.is_empty()
                && lines
                    .iter()
                    .all(|(n, l)| *n > 0 && l.contains("shop_pgdata"))
        );
        assert_eq!(filter_lines("a\nb", "").len(), 2);
    }
}

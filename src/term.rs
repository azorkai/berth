//! An interactive shell inside a container: the exec stream feeds a `vt100` screen that the UI
//! draws. Output is parsed on the engine task, not in events, so a chatty process cannot pile
//! up work behind a slow frame.

use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use tokio::sync::mpsc;

use crate::engine::{ExecInput, SharedEngine};

pub const SCROLLBACK: usize = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermStatus {
    Starting,
    Running,
    /// The process ended (`Some` = why, when it was an error).
    Ended(Option<String>),
}

pub struct TermShared {
    pub parser: vt100::Parser,
    pub status: TermStatus,
    /// Bumped on every change so the UI knows when to repaint.
    pub version: u64,
}

pub struct TermSession {
    pub container_id: String,
    pub shared: Arc<Mutex<TermShared>>,
    tx: mpsc::UnboundedSender<ExecInput>,
    abort: tokio::task::AbortHandle,
    size: (u16, u16),
}

pub fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).unwrap_or(NonZeroU16::MIN)
}

/// `sh -c` that prefers bash and falls back to sh. Windows containers get `cmd`.
pub fn shell_command(os_type: &str) -> Vec<String> {
    if os_type.eq_ignore_ascii_case("windows") {
        return vec!["cmd.exe".into()];
    }
    vec![
        "/bin/sh".into(),
        "-c".into(),
        "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi".into(),
    ]
}

impl TermSession {
    pub fn start(
        handle: &tokio::runtime::Handle,
        engine: SharedEngine,
        container_id: &str,
        cmd: Vec<String>,
        cols: u16,
        rows: u16,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shared = Arc::new(Mutex::new(TermShared {
            parser: vt100::Parser::new(nz(rows), nz(cols), SCROLLBACK),
            status: TermStatus::Starting,
            version: 0,
        }));
        let (tx, mut rx) = mpsc::unbounded_channel::<ExecInput>();
        let id = container_id.to_string();
        let sh = shared.clone();
        let task = handle.spawn(async move {
            let set = |status: TermStatus| {
                if let Ok(mut s) = sh.lock() {
                    s.status = status;
                    s.version += 1;
                }
                repaint();
            };
            let mut session = match engine.exec(&id, cmd, cols, rows).await {
                Ok(s) => s,
                Err(e) => {
                    set(TermStatus::Ended(Some(e.to_string())));
                    return;
                }
            };
            set(TermStatus::Running);
            loop {
                tokio::select! {
                    chunk = session.output.next() => match chunk {
                        Some(Ok(bytes)) => {
                            if let Ok(mut s) = sh.lock() {
                                s.parser.process(&bytes);
                                s.version += 1;
                            }
                            repaint();
                        }
                        Some(Err(e)) => {
                            set(TermStatus::Ended(Some(e.to_string())));
                            return;
                        }
                        None => {
                            set(TermStatus::Ended(None));
                            return;
                        }
                    },
                    msg = rx.recv() => match msg {
                        Some(m) => { let _ = session.input.send(m); }
                        None => {
                            let _ = session.input.send(ExecInput::Close);
                            return;
                        }
                    },
                }
            }
        });
        Self {
            container_id: container_id.to_string(),
            shared,
            tx,
            abort: task.abort_handle(),
            size: (cols, rows),
        }
    }

    pub fn send(&self, bytes: Vec<u8>) {
        let _ = self.tx.send(ExecInput::Data(bytes));
    }

    pub fn size(&self) -> (u16, u16) {
        self.size
    }

    /// Resizes the local screen and tells the engine so the TTY (and the running program)
    /// follows. No-op when the size did not change.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(2), rows.max(2));
        if (cols, rows) == self.size {
            return;
        }
        self.size = (cols, rows);
        if let Ok(mut s) = self.shared.lock() {
            s.parser.set_size(nz(rows), nz(cols));
            s.version += 1;
        }
        let _ = self.tx.send(ExecInput::Resize { cols, rows });
    }

    pub fn status(&self) -> TermStatus {
        self.shared
            .lock()
            .map(|s| s.status.clone())
            .unwrap_or(TermStatus::Ended(None))
    }

    pub fn close(&self) {
        let _ = self.tx.send(ExecInput::Close);
        self.abort.abort();
    }
}

impl Drop for TermSession {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::fake::FakeEngine;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
    }

    fn wait_for(shared: &Arc<Mutex<TermShared>>, pred: impl Fn(&TermShared) -> bool) -> bool {
        for _ in 0..200 {
            if pred(&shared.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn shell_command_prefers_bash() {
        let c = shell_command("linux");
        assert!(c.join(" ").contains("command -v bash"));
        assert_eq!(shell_command("windows"), vec!["cmd.exe".to_string()]);
    }

    #[test]
    fn typing_reaches_the_container_and_output_is_rendered() {
        let rt = rt();
        let engine: SharedEngine = Arc::new(FakeEngine::fast());
        let id = {
            let list = rt.block_on(engine.list_containers()).unwrap();
            list.into_iter().find(|c| c.name == "shop-db-1").unwrap().id
        };
        let mut t = TermSession::start(
            rt.handle(),
            engine,
            &id,
            shell_command("linux"),
            80,
            24,
            Arc::new(|| {}),
        );
        assert!(wait_for(&t.shared, |s| s.status == TermStatus::Running
            && s.parser.screen().contents().contains("root@host")));
        t.send(b"echo hello berth\r".to_vec());
        assert!(wait_for(&t.shared, |s| s
            .parser
            .screen()
            .contents()
            .contains("hello berth\nroot@host")));
        // Resizing updates the local screen immediately.
        t.resize(100, 30);
        assert_eq!(t.shared.lock().unwrap().parser.screen().size().1.get(), 100);
        assert_eq!(t.size(), (100, 30));
        t.send(b"exit\r".to_vec());
        assert!(wait_for(&t.shared, |s| matches!(
            s.status,
            TermStatus::Ended(None)
        )));
    }

    #[test]
    fn a_stopped_container_reports_why() {
        let rt = rt();
        let engine: SharedEngine = Arc::new(FakeEngine::fast());
        let id = rt
            .block_on(engine.list_containers())
            .unwrap()
            .into_iter()
            .find(|c| c.name == "scratch-alpine")
            .unwrap()
            .id;
        let t = TermSession::start(
            rt.handle(),
            engine,
            &id,
            shell_command("linux"),
            80,
            24,
            Arc::new(|| {}),
        );
        assert!(wait_for(
            &t.shared,
            |s| matches!(&s.status, TermStatus::Ended(Some(m)) if m.contains("not running"))
        ));
    }
}

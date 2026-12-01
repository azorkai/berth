//! A running log stream. The task writes straight into a bounded buffer behind a lock, so a
//! container that logs thousands of lines a second costs memory up to the cap and nothing more.

use std::sync::{Arc, Mutex};

use futures_util::StreamExt;

use crate::engine::SharedEngine;
use crate::logs::LogBuffer;
use crate::model::LogOptions;
use crate::worker::Repaint;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogStatus {
    Loading,
    Streaming,
    /// The stream ended (container stopped, or a non-follow read finished).
    Ended,
    Failed(String),
}

pub struct LogShared {
    pub buf: LogBuffer,
    pub status: LogStatus,
    pub version: u64,
}

pub struct LogSession {
    pub container_id: String,
    pub opts: LogOptions,
    pub shared: Arc<Mutex<LogShared>>,
    abort: tokio::task::AbortHandle,
}

impl LogSession {
    pub fn start(
        handle: &tokio::runtime::Handle,
        engine: SharedEngine,
        container_id: &str,
        opts: LogOptions,
        max_lines: usize,
        repaint: Repaint,
    ) -> Self {
        let shared = Arc::new(Mutex::new(LogShared {
            buf: LogBuffer::new(max_lines, 48 * 1024 * 1024, opts.timestamps),
            status: LogStatus::Loading,
            version: 0,
        }));
        let sh = shared.clone();
        let id = container_id.to_string();
        let o = opts.clone();
        let task = handle.spawn(async move {
            let mut stream = engine.logs(&id, o);
            let mut last_paint = std::time::Instant::now();
            while let Some(item) = stream.next().await {
                match item {
                    Ok(chunk) => {
                        if let Ok(mut s) = sh.lock() {
                            s.buf.push_chunk(&chunk);
                            s.status = LogStatus::Streaming;
                            s.version += 1;
                        }
                        // egui coalesces repaints, but waking it for every chunk of a flood
                        // is still wasted work.
                        if last_paint.elapsed() >= std::time::Duration::from_millis(16) {
                            repaint();
                            last_paint = std::time::Instant::now();
                        }
                    }
                    Err(e) => {
                        if let Ok(mut s) = sh.lock() {
                            s.status = LogStatus::Failed(e.to_string());
                            s.version += 1;
                        }
                        repaint();
                        return;
                    }
                }
            }
            if let Ok(mut s) = sh.lock() {
                s.status = LogStatus::Ended;
                s.version += 1;
            }
            repaint();
        });
        Self {
            container_id: container_id.to_string(),
            opts,
            shared,
            abort: task.abort_handle(),
        }
    }

    pub fn stop(&self) {
        self.abort.abort();
    }
}

impl Drop for LogSession {
    fn drop(&mut self) {
        self.abort.abort();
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

    #[test]
    fn follows_and_stays_bounded() {
        let rt = rt();
        let engine: SharedEngine = Arc::new(FakeEngine::fast());
        let id = rt
            .block_on(engine.list_containers())
            .unwrap()
            .into_iter()
            .find(|c| c.name == "shop-api-1")
            .unwrap()
            .id;
        let s = LogSession::start(
            rt.handle(),
            engine,
            &id,
            LogOptions {
                follow: true,
                timestamps: true,
                tail: Some(500),
            },
            50,
            Arc::new(|| {}),
        );
        // The fake emits a heartbeat every millisecond; the ring must hold at 50 lines.
        let mut ok = false;
        for _ in 0..300 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let g = s.shared.lock().unwrap();
            if g.buf.end_seq() > 120 {
                assert!(g.buf.len() <= 50);
                assert_eq!(g.status, LogStatus::Streaming);
                ok = true;
                break;
            }
        }
        assert!(ok, "log stream did not advance");
        s.stop();
    }

    #[test]
    fn unknown_container_fails_with_a_message() {
        let rt = rt();
        let engine: SharedEngine = Arc::new(FakeEngine::fast());
        let s = LogSession::start(
            rt.handle(),
            engine,
            "nope",
            LogOptions::default(),
            50,
            Arc::new(|| {}),
        );
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            if let LogStatus::Failed(m) = &s.shared.lock().unwrap().status {
                assert!(m.contains("No such container"));
                return;
            }
        }
        panic!("no failure reported");
    }

    #[test]
    fn non_follow_ends() {
        let rt = rt();
        let engine: SharedEngine = Arc::new(FakeEngine::fast());
        let id = rt
            .block_on(engine.list_containers())
            .unwrap()
            .into_iter()
            .next()
            .unwrap()
            .id;
        let s = LogSession::start(
            rt.handle(),
            engine,
            &id,
            LogOptions {
                follow: false,
                timestamps: false,
                tail: Some(3),
            },
            100,
            Arc::new(|| {}),
        );
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let g = s.shared.lock().unwrap();
            if g.status == LogStatus::Ended {
                assert_eq!(g.buf.len(), 3);
                return;
            }
        }
        panic!("log did not end");
    }
}

//! The background runtime: one thread running a single-threaded tokio executor. Every engine
//! call, stream and session runs there, so the UI thread never blocks and the whole app needs
//! just one extra thread.

use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::runtime::Handle;
use tokio::sync::oneshot;

pub type Repaint = Arc<dyn Fn() + Send + Sync>;

pub struct Backend {
    handle: Handle,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Backend {
    pub fn start() -> std::io::Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let handle = rt.handle().clone();
        let (stop, stopped) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("berth-engine".into())
            .spawn(move || {
                rt.block_on(async {
                    let _ = stopped.await;
                });
                // Pending tasks (open streams) are dropped with the runtime.
            })?;
        Ok(Self {
            handle,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_tasks_on_one_thread_and_stops() {
        let b = Backend::start().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..3 {
            let tx = tx.clone();
            b.handle().spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                let _ = tx.send((i, std::thread::current().name().map(String::from)));
            });
        }
        let mut got = Vec::new();
        for _ in 0..3 {
            got.push(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap());
        }
        assert!(
            got.iter()
                .all(|(_, n)| n.as_deref() == Some("berth-engine"))
        );
        drop(b);
    }
}

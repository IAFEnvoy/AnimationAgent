use super::*;
use std::sync::{Arc, Mutex, mpsc};

pub(super) struct Job<T>(Arc<Mutex<mpsc::Receiver<Result<T>>>>);
impl<T> Clone for Job<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<T: Send + 'static> Job<T> {
    pub fn spawn(ctx: &egui::Context, work: impl FnOnce() -> Result<T> + Send + 'static) -> Self {
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        Self(Arc::new(Mutex::new(rx)))
    }
    pub fn poll(&self) -> Option<Result<T>> {
        match self.0.lock().unwrap().try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!("预览任务意外结束"))),
        }
    }
}

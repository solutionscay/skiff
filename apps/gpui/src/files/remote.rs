//! Remote folder and Ledger reads share the Host route that started them.
use gpui::Context;

use crate::Workspace;

// Dropping a Tokio JoinHandle alone would leave the request running.
struct CancelOnDrop(tokio::task::AbortHandle);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Workspace {
    /// The caller checks the data connection within the route and decides
    /// whether the reply needs a redraw.
    pub(crate) fn remote_read<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) {
        let route = self.hosts.generation;
        let task = self.rt.spawn(work);
        let cancel = CancelOnDrop(task.abort_handle());
        cx.spawn(async move |this, cx| {
            let value = task.await.unwrap_or_else(|error| Err(error.to_string()));
            drop(cancel);
            let _ = this.update(cx, |view, cx| {
                view.with_host(route, |view| {
                    if !view.hosts.down {
                        done(view, value, cx);
                    }
                });
            });
        })
        .detach();
    }
}

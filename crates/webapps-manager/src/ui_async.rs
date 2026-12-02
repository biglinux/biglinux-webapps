//! Run a blocking job on a worker thread and resume on the UI thread with its
//! result, without polling: the main loop wakes only when the worker sends.

use std::thread;

use gtk4::glib;

/// Run `job` on a background thread and invoke `on_result` on the UI thread
/// with its value. When the worker dies without a value (a panic), `on_result`
/// never runs and a warning is logged; a caller that must leave a loading state
/// either way uses [`run_with_result_or_default`].
pub fn run_with_result<R, Job, OnResult>(job: Job, on_result: OnResult)
where
    R: Send + 'static,
    Job: FnOnce() -> R + Send + 'static,
    OnResult: FnOnce(R) + 'static,
{
    run_with_result_or_default(job, move |maybe_result| {
        if let Some(value) = maybe_result {
            on_result(value);
        } else {
            log::warn!("Background job did not produce a result (worker exited early)");
        }
    });
}

/// Like [`run_with_result`] but always invokes the callback, with `Some` when
/// the worker produced a value and `None` when it was dropped (panic, OS kill).
/// Use this when the UI must clear a "loading" state regardless of outcome.
pub fn run_with_result_or_default<R, Job, OnResult>(job: Job, on_result: OnResult)
where
    R: Send + 'static,
    Job: FnOnce() -> R + Send + 'static,
    OnResult: FnOnce(Option<R>) + 'static,
{
    let (sender, receiver) = async_channel::bounded::<R>(1);
    thread::spawn(move || {
        let value = job();
        // best-effort send: receiver may have been dropped if the dialog closed
        let _ = sender.send_blocking(value);
    });

    glib::MainContext::default().spawn_local(async move {
        on_result(receiver.recv().await.ok());
    });
}

mod http;
mod original;
mod units;

use std::net::SocketAddr;

use axum::serve::ListenerExt;
use original::shutdown_signal;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[tokio::main]
async fn main() {
    original::report_fallbacks();
    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8080);
    // Bind first: a second instance fails here, before it starts an original of its own.
    // Loopback only, as `--host 127.0.0.1` in production: never widen the listen address.
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
        .await
        .expect("binding the port");
    let listener = listener.tap_io(|tcp| {
        let _ = tcp.set_nodelay(true);
    });
    let original = original::Original::start().await;
    // Keep the original alive: a Node gateway that crashed used to leave every fallback at 502
    // until someone restarted the whole service.
    let watcher = original.clone();
    tokio::spawn(async move {
        let mut missed_liveness = 0u32;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if original::stopping() {
                break;
            }
            if watcher.ensure_alive().await {
                missed_liveness = 0;
                continue;
            }
            if watcher.responsive().await {
                missed_liveness = 0;
                continue;
            }
            // Three misses (~9s plus probe budget) mean the process is wedged, not busy.
            missed_liveness += 1;
            if missed_liveness >= 3 {
                let _ = watcher.restart().await;
                missed_liveness = 0;
            }
        }
    });
    let app = units::router().with_state(original.clone());
    let serving = axum::serve(listener, app).with_graceful_shutdown(shutdown_signal());
    tokio::select! {
        served = std::future::IntoFuture::into_future(serving) => served.expect("serving"),
        () = async {
            shutdown_signal().await;
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        } => {}
    }
    original.stop();
}

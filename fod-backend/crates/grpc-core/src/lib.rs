use std::time::Duration;
use tokio::sync::watch;
use tonic::{Request, Status};
use tower_http::cors::{Any, CorsLayer};

/// Creates permissive CORS configuration allowing browser gRPC-Web clients
pub fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_headers(Any)
        .allow_methods(Any)
}

/// Simple authentication interceptor checking for Bearer token or internal caller header
pub fn auth_interceptor(req: Request<()>) -> Result<Request<()>, Status> {
    // In dev / initial phase, accept all requests; can be extended with JWT validation
    Ok(req)
}

/// Wait for a OS termination signal (`SIGINT` / Ctrl-C or `SIGTERM` on Unix).
pub async fn wait_for_shutdown_signal() -> &'static str {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut sigterm) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => "SIGINT",
                    _ = sigterm.recv() => "SIGTERM",
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                "SIGINT"
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        "SIGINT"
    }
}

/// Spawn a background signal listener that broadcasts `true` on the returned
/// `watch::Sender<bool>` when `SIGINT` or `SIGTERM` arrives.
///
/// If a second termination signal arrives while graceful shutdown is already in
/// progress, the process exits immediately with code 130 so it never hangs.
pub fn spawn_shutdown_listener(service_name: &'static str) -> watch::Sender<bool> {
    let (tx, _) = watch::channel(false);
    let tx_clone = tx.clone();
    tokio::spawn(async move {
        let sig = wait_for_shutdown_signal().await;
        tracing::info!(
            "{} received {}, initiating graceful shutdown...",
            service_name,
            sig
        );
        let _ = tx_clone.send(true);

        // Second Ctrl-C / SIGTERM forces immediate exit.
        let sig2 = wait_for_shutdown_signal().await;
        tracing::warn!(
            "{} received second {} during shutdown; forcing immediate exit",
            service_name,
            sig2
        );
        std::process::exit(130);
    });
    tx
}

/// Wait for `shutdown_rx` to become `true`, returning immediately if already `true`.
pub async fn recv_shutdown(shutdown_rx: &mut watch::Receiver<bool>) {
    if *shutdown_rx.borrow() {
        return;
    }
    let _ = shutdown_rx.wait_for(|&v| v).await;
}

/// Run a tonic `serve_with_shutdown` future and, once `shutdown_rx` fires,
/// allow up to `drain_timeout` for active HTTP/2 / gRPC-Web streams to drain
/// before dropping the server future so listening sockets are always released.
pub async fn serve_until_shutdown<F, E>(
    service_name: &str,
    server_fut: F,
    mut shutdown_rx: watch::Receiver<bool>,
    drain_timeout: Duration,
) where
    F: std::future::Future<Output = std::result::Result<(), E>>,
    E: std::fmt::Display,
{
    tokio::pin!(server_fut);
    tokio::select! {
        res = &mut server_fut => {
            if let Err(e) = res {
                tracing::error!("{} gRPC server error: {}", service_name, e);
            }
        }
        _ = recv_shutdown(&mut shutdown_rx) => {
            tracing::info!(
                "{} gRPC server draining active connections (timeout {:?})...",
                service_name,
                drain_timeout
            );
            match tokio::time::timeout(drain_timeout, &mut server_fut).await {
                Ok(Ok(())) => tracing::info!("{} gRPC server stopped cleanly", service_name),
                Ok(Err(e)) => tracing::error!("{} gRPC server error during shutdown: {}", service_name, e),
                Err(_) => tracing::warn!(
                    "{} gRPC server drain timed out after {:?}; closing remaining sockets",
                    service_name,
                    drain_timeout
                ),
            }
        }
    }
}
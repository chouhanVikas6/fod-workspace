use std::time::{Duration, Instant};

use proto_defination::bite::bite_service_client::BiteServiceClient;
use proto_defination::bite::{BiteState, BiteStreamSubscription, GetBiteStateRequest};
use tokio_stream::StreamExt;
use tonic::Request;

use crate::state::{DriverState, DriverTelemetryEvent, apply_bite_gps};

pub fn spawn(state: DriverState) {
    tokio::spawn(async move {
        let mut backoff = Duration::from_secs(1);

        loop {
            let endpoint_str = state.cfg.car_backend_url.clone();
            tracing::info!(endpoint = %endpoint_str, "Connecting to Car BiteService for driver telemetry");

            let endpoint = match tonic::transport::Endpoint::from_shared(endpoint_str.clone()) {
                Ok(ep) => ep
                    .connect_timeout(Duration::from_millis(3000))
                    .tcp_nodelay(true)
                    .tcp_keepalive(Some(Duration::from_secs(10)))
                    .http2_keep_alive_interval(Duration::from_secs(10))
                    .keep_alive_timeout(Duration::from_secs(20))
                    .keep_alive_while_idle(true),
                Err(err) => {
                    tracing::warn!(endpoint = %endpoint_str, error = %err, "Invalid CAR_BACKEND_URL");
                    mark_disconnected(&state).await;
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    continue;
                }
            };

            match BiteServiceClient::connect(endpoint).await {
                Ok(mut client) => {
                    tracing::info!(endpoint = %endpoint_str, "Connected to Car BiteService");
                    backoff = Duration::from_secs(1);

                    // Immediate initial fetch so the UI hydrates right away
                    let t0 = Instant::now();
                    if let Ok(Ok(resp)) = tokio::time::timeout(
                        Duration::from_secs(3),
                        client.get_bite_state(Request::new(GetBiteStateRequest {})),
                    )
                    .await
                    {
                        let ping_ms = t0.elapsed().as_millis() as u32;
                        emit_bite(&state, resp.into_inner(), ping_ms).await;
                    }

                    let mut stream_opt = match client
                        .stream_bite_health(Request::new(BiteStreamSubscription {
                            interval_ms: 200,
                        }))
                        .await
                    {
                        Ok(resp) => Some(resp.into_inner()),
                        Err(err) => {
                            tracing::debug!(error = %err, "stream_bite_health unavailable, using polling fallback");
                            None
                        }
                    };

                    let mut poll_interval = tokio::time::interval(Duration::from_secs(1));
                    poll_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    let mut consecutive_failures: u32 = 0;

                    loop {
                        tokio::select! {
                            _ = poll_interval.tick() => {
                                let t_poll = Instant::now();
                                match tokio::time::timeout(
                                    Duration::from_secs(5),
                                    client.get_bite_state(Request::new(GetBiteStateRequest {})),
                                ).await {
                                    Ok(Ok(resp)) => {
                                        consecutive_failures = 0;
                                        let ping_ms = t_poll.elapsed().as_millis() as u32;
                                        emit_bite(&state, resp.into_inner(), ping_ms).await;
                                    }
                                    Ok(Err(err)) => {
                                        consecutive_failures += 1;
                                        tracing::warn!(error = %err, consecutive_failures, "BiteService get_bite_state failed");
                                        if consecutive_failures >= 3 {
                                            break;
                                        }
                                    }
                                    Err(_) => {
                                        consecutive_failures += 1;
                                        tracing::warn!(consecutive_failures, "BiteService get_bite_state timed out");
                                        if consecutive_failures >= 3 {
                                            break;
                                        }
                                    }
                                }
                            }
                            item = async {
                                match &mut stream_opt {
                                    Some(st) => st.next().await,
                                    None => std::future::pending().await,
                                }
                            } => {
                                match item {
                                    Some(Ok(bite)) => {
                                        consecutive_failures = 0;
                                        emit_bite(&state, bite, 0).await;
                                    }
                                    Some(Err(err)) => {
                                        tracing::debug!(error = %err, "BiteService stream errored");
                                        stream_opt = None;
                                    }
                                    None => {
                                        stream_opt = None;
                                    }
                                }
                            }
                        }
                    }

                    tracing::warn!("Car BiteService loop exited; reconnecting...");
                    mark_disconnected(&state).await;
                }
                Err(err) => {
                    tracing::debug!(error = %err, endpoint = %endpoint_str, "Car BiteService connect failed");
                    mark_disconnected(&state).await;
                }
            }

            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(10));
        }
    });
}

async fn emit_bite(state: &DriverState, bite: BiteState, ping_ms: u32) {
    let evt = {
        let mut snap = state.snapshot.write().await;
        apply_bite_gps(&mut snap, &bite, ping_ms)
    };
    state.emit_event("driver:telemetry", &evt).await;
}

async fn mark_disconnected(state: &DriverState) {
    let evt = {
        let mut snap = state.snapshot.write().await;
        snap.connected = false;
        snap.car_data.base_connected = false;
        snap.car_data.vel = 0.0;
        DriverTelemetryEvent {
            connected: snap.connected,
            ping_ms: snap.ping_ms,
            has_valid_gps: snap.has_valid_gps,
            car_data: snap.car_data.clone(),
        }
    };
    state.emit_event("driver:telemetry", &evt).await;
}

use proto_defination::bite::bite_service_server::BiteService;
use proto_defination::bite::{
    BiteState, BiteStreamSubscription, GetBiteStateRequest, GetHistoricalDataRequest,
    HistoricalBiteResponse, ReportCollectorLocationRequest, ReportCollectorLocationResponse,
};
use proto_defination::fod_group::FodGroupEntity;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::WatchStream;
use tonic::{Request, Response, Status};
use zoid_bite::BiteAggregator;

pub struct BiteServiceImpl {
    aggregator: Arc<BiteAggregator>,
    group_tx: broadcast::Sender<FodGroupEntity>,
}

impl BiteServiceImpl {
    pub fn new(
        aggregator: Arc<BiteAggregator>,
        group_tx: broadcast::Sender<FodGroupEntity>,
    ) -> Self {
        Self {
            aggregator,
            group_tx,
        }
    }
}

fn enrich_available_collectors(
    mut state: BiteState,
    group_tx: &broadcast::Sender<FodGroupEntity>,
) -> BiteState {
    let now_ms = chrono::Utc::now().timestamp_millis();
    BiteAggregator::prune_stale_collectors(&mut state, now_ms, BiteAggregator::COLLECTOR_STALE_MS);
    let collector_count = group_tx.receiver_count().max(state.collectors.len());
    state
        .available_devices
        .retain(|d| !d.starts_with("collector"));
    for idx in 1..=collector_count {
        state
            .available_devices
            .push(format!("collector_{:02}", idx));
    }
    state
}

#[tonic::async_trait]
impl BiteService for BiteServiceImpl {
    async fn get_bite_state(
        &self,
        _request: Request<GetBiteStateRequest>,
    ) -> Result<Response<BiteState>, Status> {
        let state = enrich_available_collectors(self.aggregator.current_state(), &self.group_tx);
        Ok(Response::new(state))
    }

    async fn get_historical_data(
        &self,
        request: Request<GetHistoricalDataRequest>,
    ) -> Result<Response<HistoricalBiteResponse>, Status> {
        let limit = request.into_inner().limit as usize;
        let history = self.aggregator.get_history(limit).await;
        Ok(Response::new(HistoricalBiteResponse { history }))
    }

    type StreamBiteHealthStream =
        Pin<Box<dyn tokio_stream::Stream<Item = Result<BiteState, Status>> + Send + 'static>>;

    async fn stream_bite_health(
        &self,
        _request: Request<BiteStreamSubscription>,
    ) -> Result<Response<Self::StreamBiteHealthStream>, Status> {
        let rx = self.aggregator.subscribe();
        let group_tx = self.group_tx.clone();
        let stream = WatchStream::new(rx)
            .map(move |state| Ok(enrich_available_collectors(state, &group_tx)));
        Ok(Response::new(Box::pin(stream)))
    }

    async fn report_collector_location(
        &self,
        request: Request<ReportCollectorLocationRequest>,
    ) -> Result<Response<ReportCollectorLocationResponse>, Status> {
        if let Some(collector) = request.into_inner().collector {
            self.aggregator.upsert_collector_location(collector).await;
        }
        Ok(Response::new(ReportCollectorLocationResponse { ok: true }))
    }
}

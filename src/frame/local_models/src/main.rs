use buckyos_api::{
    init_buckyos_api_runtime, set_buckyos_api_runtime, BuckyOSRuntimeType, LOCAL_MODELS_HTTP_PATH,
    LOCAL_MODELS_SERVICE_NAME, LOCAL_MODELS_SERVICE_PORT,
};
use buckyos_http_server::Runner;
use local_models::aicc::RuntimeAicc;
use local_models::control::{SystemClock, SystemConfigControl};
use local_models::feed::open_model_app_feed;
use local_models::server::{LocalModelsServer, SessionAuthorizer};
use local_models::service::{Catalog, FeedCatalog, LocalModels, NoCatalog, ServiceConfig};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

fn fail(what: &str, e: impl std::fmt::Display) -> ! {
    log::error!("{what}: {e}");
    std::process::exit(1);
}

async fn service_main() {
    let mut runtime = init_buckyos_api_runtime(LOCAL_MODELS_SERVICE_NAME, None, BuckyOSRuntimeType::KernelService)
        .await
        .unwrap_or_else(|e| fail("init runtime failed", e));
    runtime.login().await.unwrap_or_else(|e| fail("login failed", e));
    runtime.renew_token_from_verify_hub().await.unwrap_or_else(|e| fail("token exchange failed", e));
    runtime.set_main_service_port(LOCAL_MODELS_SERVICE_PORT).await;
    let system_config_url = runtime.get_system_config_url();
    let node_id = runtime
        .device_config
        .as_ref()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| fail("start failed", "no device document (BUCKYOS_THIS_DEVICE)"));
    set_buckyos_api_runtime(runtime).unwrap_or_else(|e| fail("set runtime failed", e));

    let data_dir = buckyos_kit::get_buckyos_service_data_dir(LOCAL_MODELS_SERVICE_NAME);
    let root = buckyos_kit::get_buckyos_root_dir();
    let catalog: Arc<dyn Catalog> = match open_model_app_feed(data_dir, &root, &system_config_url).await {
        Ok(feed) => {
            feed.start().await;
            Arc::new(FeedCatalog(feed))
        }
        Err(e) => {
            log::warn!("the local-models feed did not open ({e}); catalog.list stays empty");
            Arc::new(NoCatalog)
        }
    };

    let config = ServiceConfig { node_id, ..ServiceConfig::default() };
    let svc = LocalModels::new(Arc::new(SystemConfigControl::default()), Arc::new(SystemClock), catalog, config)
        .await
        .unwrap_or_else(|e| fail("start failed", e));
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, LOCAL_MODELS_SERVICE_PORT));
    let runner = Runner::with_addr(addr);
    runner
        .add_http_server(LOCAL_MODELS_HTTP_PATH.to_string(), Arc::new(LocalModelsServer::new(svc.clone(), Arc::new(SessionAuthorizer))))
        .unwrap_or_else(|e| fail("route failed", e));
    log::info!("local-models listening on {addr}");
    // The listener first: registering with AICC makes it probe the entry right away.
    let server = tokio::spawn(async move { runner.run().await });
    let _loops = svc.spawn_loops(Arc::new(RuntimeAicc));
    match server.await {
        Ok(Err(e)) => fail("server stopped", e),
        Err(e) => fail("server stopped", e),
        Ok(Ok(())) => {}
    }
}

fn main() {
    buckyos_kit::init_logging("local_models", true);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|e| fail("tokio runtime", e));
    rt.block_on(service_main());
}

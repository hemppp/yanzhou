//! 代理层契约：插件宿主未配置/未启动时必须是 503 SERVICE_UNAVAILABLE，
//! 而不是静默 404（/api/plugins 精确路径同样适用）。

async fn spawn_router(router: axum::Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind test listener");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        axum::serve(listener, router).await.expect("test server");
    });
    addr
}

async fn assert_unavailable(url: String) {
    let response = reqwest::get(url).await.expect("request");
    assert_eq!(
        response.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        "expected 503, got {}",
        response.status()
    );
    let body: serde_json::Value = response.json().await.expect("json body");
    assert_eq!(body["error"]["code"], "SERVICE_UNAVAILABLE");
}

#[tokio::test]
async fn unconfigured_proxy_is_unavailable() {
    let addr = spawn_router(novel_plugin_host::router(None)).await;
    assert_unavailable(format!("http://{addr}/api/plugins/example")).await;
    assert_unavailable(format!("http://{addr}/api/plugins")).await;
}

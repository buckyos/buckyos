mod common;
use common::*;
use reqwest::StatusCode;
use std::time::Duration;

#[tokio::test]
async fn signed_requests_enforce_all_listener_and_role_boundaries() -> Result<(), String> {
    let port = choose_free_port().map_err(|e| e.to_string())?;
    let cluster = format!("klog_auth_http_{port}");
    let mut node = spawn_node(1, port, &cluster, true, &[], "voter").await?;
    wait_single_node_leader(port, 1, Duration::from_secs(20)).await?;
    let http = reqwest::Client::new();
    for (port, method, path) in [
        (node.port, reqwest::Method::POST, "/klog/vote"),
        (
            node.inter_node_port,
            reqwest::Method::GET,
            "/klog/data/query",
        ),
        (
            node.admin_port,
            reqwest::Method::GET,
            "/klog/admin/cluster-state",
        ),
        (node.rpc_port, reqwest::Method::GET, "/klog/data/query"),
    ] {
        let response = http
            .request(method, format!("http://127.0.0.1:{port}{path}"))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let reader = security::signer(&cluster, 1, 33);
    let admin = security::signer(&cluster, 1, 0);
    let write_url = format!("http://127.0.0.1:{}/klog/data/append", node.rpc_port);
    let admin_url = format!(
        "http://127.0.0.1:{}/klog/admin/remove-learner?node_id=1",
        node.admin_port
    );
    for builder in [
        http.post(&write_url)
            .json(&serde_json::json!({"message":"forbidden"})),
        http.post(admin_url),
    ] {
        let response = klog::auth::send_request(builder, Some(&reader), Some(1))
            .await
            .map_err(|e| e.to_string())?;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    let peer_url = format!("http://127.0.0.1:{}/klog/vote", node.port);
    assert_eq!(
        klog::auth::send_request(http.post(peer_url), Some(&admin), Some(1))
            .await
            .map_err(|e| e.to_string())?
            .status(),
        StatusCode::FORBIDDEN
    );
    let read_url = format!("http://127.0.0.1:{}/klog/data/query", node.rpc_port);
    let mut request = http.get(&read_url).build().unwrap();
    reader.sign_request(&mut request, Some(1)).unwrap();
    let replay = request.try_clone().unwrap();
    assert_eq!(
        http.execute(request).await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        http.execute(replay).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let other_cluster = security::signer("unrelated-cluster", 1, 0);
    for (signer, recipient) in [(&other_cluster, 1), (&admin, 2)] {
        assert_eq!(
            klog::auth::send_request(http.get(&read_url), Some(signer), Some(recipient))
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let mut tampered = http
        .post(&write_url)
        .json(&serde_json::json!({"message":"signed"}))
        .build()
        .unwrap();
    admin.sign_request(&mut tampered, Some(1)).unwrap();
    *tampered.body_mut() = Some(reqwest::Body::from(r#"{"message":"changed"}"#));
    assert_eq!(
        http.execute(tampered).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let state = fetch_cluster_state(&http, port).await?;
    assert_eq!(state.voters, vec![1]);
    assert!(
        query_logs(&http, node.rpc_port, None, None, Some(10), None)
            .await?
            .items
            .is_empty()
    );
    node.stop().await;
    Ok(())
}

#[tokio::test]
async fn membership_guards_and_removed_node_restart() -> Result<(), String> {
    let ports = choose_unique_ports(3)?;
    let cluster = format!("klog_member_guards_{}", ports[0]);
    let mut first = spawn_node(1, ports[0], &cluster, true, &[], "voter").await?;
    wait_single_node_leader(ports[0], 1, Duration::from_secs(20)).await?;
    let http = reqwest::Client::new();
    let before = fetch_cluster_state(&http, ports[0])
        .await?
        .membership_version
        .unwrap();
    let mut second = spawn_node(
        2,
        ports[1],
        &cluster,
        false,
        &[format!("127.0.0.1:{}", ports[0])],
        "learner",
    )
    .await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if fetch_cluster_state(&http, ports[0])
            .await?
            .learners
            .contains(&2)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "learner did not join"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let base = format!("http://127.0.0.1:{}/klog/admin", first.admin_port);
    for (suffix, expected) in [
        (
            format!("change-membership?voters=1&expected_membership={before}"),
            StatusCode::CONFLICT,
        ),
        (
            "change-membership?voters=1".into(),
            StatusCode::PRECONDITION_REQUIRED,
        ),
        ("remove-learner?node_id=1".into(), StatusCode::BAD_REQUEST),
        ("promote-learner?node_id=3".into(), StatusCode::BAD_REQUEST),
        (
            format!("add-learner?node_id=2&addr=127.0.0.1&port={}", ports[2]),
            StatusCode::CONFLICT,
        ),
    ] {
        let response = http
            .post(format!("{base}/{suffix}"))
            .send_signed()
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status();
        assert_eq!(
            status,
            expected,
            "{suffix}: {}",
            response.text().await.unwrap()
        );
    }
    let response = http
        .post(format!(
            "{base}/add-learner?node_id=3&addr=127.0.0.1&port={}&blocking=false",
            ports[2]
        ))
        .send_signed()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        http.post(format!("{base}/promote-learner?node_id=3"))
            .send_signed()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        http.post(format!("{base}/remove-learner?node_id=2"))
            .send_signed()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    restart_node(&mut second).await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after = fetch_cluster_state(&http, ports[0]).await?;
    assert_eq!(after.voters, vec![1]);
    assert!(!after.learners.contains(&2));
    assert_eq!(
        http.get(format!(
            "http://127.0.0.1:{}/klog/admin/ready",
            second.admin_port
        ))
        .send_signed()
        .await
        .unwrap()
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    first.stop().await;
    second.stop().await;
    Ok(())
}

#[tokio::test]
async fn persistent_identity_rejects_reconfiguration_and_keeps_data() -> Result<(), String> {
    let port = choose_free_port().map_err(|e| e.to_string())?;
    let cluster = format!("klog_identity_restart_{port}");
    let mut node = spawn_node(1, port, &cluster, true, &[], "voter").await?;
    wait_single_node_leader(port, 1, Duration::from_secs(20)).await?;
    let http = reqwest::Client::new();
    let appended = append_log(&http, node.rpc_port, "preserved", None, None).await?;
    node.stop().await;
    let config = std::fs::read_to_string(&node.config_path).unwrap();
    let identity = std::fs::read(node.data_dir.join("identity.json")).unwrap();
    std::fs::write(
        &node.config_path,
        config.replace(&format!("id = \"{cluster}\""), "id = \"wrong-cluster\""),
    )
    .unwrap();
    assert!(restart_node(&mut node).await.is_err());
    assert_eq!(
        std::fs::read(node.data_dir.join("identity.json")).unwrap(),
        identity
    );
    std::fs::write(&node.config_path, config).unwrap();
    restart_node(&mut node).await?;
    wait_single_node_leader(port, 1, Duration::from_secs(20)).await?;
    let rows = query_logs(
        &http,
        node.rpc_port,
        Some(appended.id),
        Some(appended.id),
        Some(1),
        None,
    )
    .await?;
    assert_eq!(rows.items[0].message, "preserved");
    node.stop().await;
    Ok(())
}

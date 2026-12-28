mod common;
use common::*;
use std::time::Duration;

#[tokio::test]
async fn only_designated_node_can_bootstrap() -> Result<(), String> {
    let ports = choose_unique_ports(2)?;
    let cluster = format!("klog_bootstrap_{}_{}", ports[0], ports[1]);
    let mut first = spawn_node(1, ports[0], &cluster, true, &[], "voter").await?;
    wait_single_node_leader(ports[0], 1, Duration::from_secs(20)).await?;
    let duplicate = spawn_node(2, ports[1], &cluster, true, &[], "voter").await;
    assert!(
        duplicate.is_err(),
        "second bootstrap must fail before starting a cluster"
    );
    let mut second = spawn_node(
        2,
        ports[1],
        &cluster,
        false,
        &[format!("127.0.0.1:{}", ports[0])],
        "voter",
    )
    .await?;
    wait_cluster_voters(&ports, &[1, 2], Duration::from_secs(45)).await?;
    first.stop().await;
    second.stop().await;
    Ok(())
}

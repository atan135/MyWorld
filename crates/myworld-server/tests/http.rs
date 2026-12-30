use myworld_server::{Result, Runtime, serve};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

async fn clients(root: &Path, url: &str) -> Result<()> {
    let keys = root.join("keys/world-demo");
    let alpha = Client::builder().no_proxy().build()?;
    let beta = Client::builder().no_proxy().build()?;
    let token = |name: &str| std::fs::read_to_string(keys.join(format!("actor-{name}.key")));
    while !keys.join("actor-beta.key").exists() {
        sleep(Duration::from_millis(5)).await;
    }
    let a = token("alpha")?;
    let b = token("beta")?;
    assert_ne!(a, b);
    let public = format!("{url}/charter");
    let inbox = format!("{url}/inbox");
    let act = format!("{url}/actions");
    let observe = format!("{url}/observe");
    assert_eq!(
        alpha.get(&public).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        alpha.get(&public).bearer_auth("bad").send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    let charter: Value = alpha
        .get(&public)
        .bearer_auth(&a)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(charter["actor"], "alpha");
    assert_eq!(charter["operations"], json!([17, 42]));
    let target = charter["tick"].as_i64().unwrap() + 3;
    let forged = json!({"id":1,"actor":"beta","action":{"kind":"wait"}});
    assert_eq!(
        alpha
            .post(&act)
            .bearer_auth(&a)
            .json(&forged)
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    let plan =
        |x: i32| json!({"id":1,"at":target,"action":{"kind":"operate","x":x,"y":1,"code":42}});
    let first: Value = alpha
        .post(&act)
        .bearer_auth(&a)
        .json(&plan(2))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(first["status"], "queued");
    alpha
        .post(&act)
        .bearer_auth(&a)
        .json(&json!({"id":2,"at":target,"action":{"kind":"say","text":"hello"}}))
        .send()
        .await?
        .error_for_status()?;
    drop(alpha);
    let own: Value = beta
        .get(&inbox)
        .bearer_auth(&b)
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(own["plans"], json!([]));
    beta.post(&act)
        .bearer_auth(&b)
        .json(&plan(4))
        .send()
        .await?
        .error_for_status()?;
    loop {
        let status: Value = beta
            .get(&inbox)
            .bearer_auth(&b)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if status["tick"].as_i64().unwrap() >= target {
            assert_eq!(status["messages"][0]["text"], "hello");
            assert_eq!(status["plans"][0]["status"], "settled");
            break;
        }
        sleep(Duration::from_millis(25)).await;
    }
    let seen: Value = beta
        .post(&observe)
        .bearer_auth(&b)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(seen["tick"], target);
    let cells = seen["cells"].as_array().unwrap();
    assert!(cells.iter().all(|c| c["x"] != 2 && c["x"] != 6));
    assert!(cells.contains(&json!({"x":3,"y":1,"state":9})));
    for data in [seen, own, charter, first] {
        let encoded = data.to_string();
        for secret in [
            "phase-a",
            "transitions",
            "seed",
            "program",
            "threshold",
            "policy",
            &a,
            &b,
        ] {
            assert!(!encoded.contains(secret));
        }
    }
    Ok(())
}

#[tokio::test]
async fn independent_http_clients_disconnect_and_share_only_local_results() -> Result<()> {
    let root = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let runtime = Runtime::demo(root.path()).await?;
    let keys = root.path().join("keys");
    tokio::select! {
        outcome=serve(listener,runtime,&keys)=>{outcome?;panic!("unexpected stop")},
        result=timeout(Duration::from_secs(12),clients(root.path(),&url))=>result??,
    }
    let restarted = Runtime::demo(root.path()).await?;
    assert_eq!(restarted.store_id(), "demo");
    Ok(())
}

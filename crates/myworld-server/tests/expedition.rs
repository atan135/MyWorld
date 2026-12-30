use myworld_server::{Result, Runtime, serve};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

async fn explore(dir: &Path, base: &str) -> Result<()> {
    let client = Client::builder().no_proxy().build()?;
    let keys = dir.join("keys/world-trial");
    while !keys.join("observer.html").exists() {
        sleep(Duration::from_millis(10)).await;
    }
    let token = fs::read_to_string(keys.join("observer.key"))?;
    let watch = format!("{base}/watch/frames/latest");
    assert_eq!(
        client.get(&watch).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    let mut identities = std::collections::BTreeSet::new();
    for name in ["atlas", "nova", "lyra", "echo"] {
        let input = fs::read_to_string(keys.join(format!("join-{name}.json")))?;
        assert!(!input.contains(&token));
        let config: Value = serde_json::from_str(&input)?;
        assert_eq!(config["base_url"], format!("{base}/v1"));
        let auth = config["headers"]["Authorization"].as_str().unwrap();
        assert!(identities.insert(auth.to_owned()));
        assert_eq!(
            client
                .get(&watch)
                .header("Authorization", auth)
                .send()
                .await?
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let view: Value = client
            .post(format!("{base}/v1/observe"))
            .header("Authorization", auth)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(view["actor"], name);
        assert_eq!(view["cells"].as_array().unwrap().len(), 25);
        assert!(view.get("views").is_none());
        if name == "atlas" {
            client
                .post(format!("{base}/v1/ack"))
                .header("Authorization", auth)
                .json(&json!({"tick":view["tick"]}))
                .send()
                .await?
                .error_for_status()?;
        }
    }
    assert_eq!(
        client
            .post(format!("{base}/v1/actions"))
            .bearer_auth(&token)
            .json(&json!({"id":1,"action":{"kind":"wait"}}))
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let snapshot: Value = client
        .get(&watch)
        .bearer_auth(&token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(
        snapshot["frames"][0]["cells"].as_array().unwrap().len(),
        589
    );
    let views: usize = snapshot["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["views"].as_object().unwrap().len())
        .sum();
    assert_eq!(views, 4);
    let raw = snapshot.to_string();
    for private in [
        "program",
        "transitions",
        "priority",
        "source-0",
        "policy",
        &token,
    ] {
        assert!(!raw.contains(private))
    }
    for identity in identities {
        assert!(!raw.contains(&identity[7..]));
    }
    Ok(())
}

#[tokio::test]
async fn four_private_connections_and_read_only_observer() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let world = Runtime::play(dir.path(), "trial", 4).await?;
    let keys = dir.path().join("keys");
    tokio::select! {
        result=serve(listener,world,&keys)=>{result?;panic!("early exit")},
        result=timeout(Duration::from_secs(12),explore(dir.path(),&base))=>result??,
    }
    Ok(())
}

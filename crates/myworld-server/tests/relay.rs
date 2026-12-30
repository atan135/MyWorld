use myworld_server::{Limits, Result, Runtime, serve_with_limits};
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, time::Duration};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

async fn exercise(base: &str, folder: &Path) -> Result<()> {
    let mut clients = vec![];
    let mut identities = BTreeSet::new();
    let watch = format!("{base}/watch/frames/latest");
    for name in ["aster", "birch", "coral", "dune"] {
        let data: Value =
            serde_json::from_slice(&fs::read(folder.join(format!("join-{name}.json")))?)?;
        assert_eq!(data["actor"], name);
        assert_eq!(data["base_url"], format!("{base}/v1"));
        let auth = data["headers"]["Authorization"].as_str().unwrap();
        assert!(identities.insert(auth.to_owned()));
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, auth.parse()?);
        let client = Client::builder()
            .no_proxy()
            .default_headers(headers)
            .build()?;
        assert_eq!(
            client.get(&watch).send().await?.status(),
            StatusCode::UNAUTHORIZED
        );
        let charter: Value = client
            .get(format!("{base}/v1/charter"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(charter["actor"], name);
        assert_eq!(charter["waiting_for_start"], true);
        let inbox: Value = client
            .get(format!("{base}/v1/inbox"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(inbox["last_id"], 0);
        for field in [
            "previous",
            "blocked_states",
            "transitions",
            "spawn_position",
            "duration",
            "program",
        ] {
            assert!(!format!("{data}{charter}{inbox}").contains(field));
        }
        clients.push(client);
    }
    let actions = format!("{base}/v1/actions");
    let invalid = json!({"id":1,"action":{"kind":"move","dx":2,"dy":0}});
    assert_eq!(
        clients[0]
            .post(&actions)
            .json(&invalid)
            .send()
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    let observer = Client::builder().no_proxy().build()?;
    let token = fs::read_to_string(folder.join("observer.key"))?;
    let latest = || observer.get(&watch).bearer_auth(&token);
    sleep(Duration::from_millis(1100)).await;
    let frame: Value = latest().send().await?.error_for_status()?.json().await?;
    assert_eq!(frame["waiting_for_start"], true);
    assert_eq!(frame["tick"], 0);

    for client in &clients {
        let view: Value = client
            .post(format!("{base}/v1/observe"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(view["nearby"], json!([]));
        assert_eq!(view["cells"].as_array().unwrap().len(), 25);
        let x = view["position"]["x"].as_i64().unwrap();
        let y = view["position"]["y"].as_i64().unwrap();
        for (at, act) in [
            (6, json!({"kind":"move","dx":1,"dy":0})),
            (7, json!({"kind":"operate","x":x+1,"y":y,"code":81})),
            (8, json!({"kind":"move","dx":1,"dy":0})),
        ] {
            let request = json!({"id":at,"at":at,"action":act});
            let queued: Value = client
                .post(&actions)
                .json(&request)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(queued["status"], "queued");
        }
    }
    loop {
        sleep(Duration::from_millis(200)).await;
        let frame: Value = latest().send().await?.error_for_status()?.json().await?;
        assert_eq!(frame["waiting_for_start"], false);
        if frame["tick"].as_i64().unwrap() >= 8 {
            break;
        }
    }
    for client in clients {
        let inbox: Value = client
            .get(format!("{base}/v1/inbox"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(inbox["plans"][0]["status"], "unreachable");
        assert_eq!(inbox["plans"][1]["status"], "settled");
        assert_eq!(inbox["plans"][2]["status"], "settled");
    }
    Ok(())
}

#[tokio::test]
async fn four_new_clients_wait_for_first_observation_and_change_access() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let world = Runtime::relay(dir.path(), "trial", 4).await?;
    let keys = dir.path().join("keys");
    let folder = keys.join("world-trial");
    let limits: Limits = serde_json::from_str(include_str!("../examples/relay-limits.json"))?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::select! {
        biased;
        result=serve_with_limits(listener,world,&keys,limits)=>{result?;panic!("early exit")},
        result=timeout(Duration::from_secs(20),exercise(&base,&folder))=>result??,
    }
    Ok(())
}

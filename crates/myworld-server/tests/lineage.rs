use myworld_server::{Limits, Result, Runtime, serve_with_limits};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, time::Duration};
use tokio::{net::TcpListener, time::timeout};

async fn three_groups(base: &str, folder: &Path, slots: [&str; 4]) -> Result<()> {
    let host = Client::builder().no_proxy().build()?;
    let operator = fs::read_to_string(folder.join("operator.key"))?;
    let observer = fs::read_to_string(folder.join("observer.key"))?;
    let change = |key: &str, n| {
        host.post(format!("{base}/host/generation"))
            .bearer_auth(key)
            .json(&json!({"generation":n}))
    };
    let charter = format!("{base}/v1/charter");
    let watch = format!("{base}/watch/frames/latest");
    assert_eq!(
        change(&observer, 2).send().await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        host.get(&watch)
            .bearer_auth(&operator)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        host.get(&charter)
            .bearer_auth(&operator)
            .send()
            .await?
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let mut tokens = BTreeSet::<String>::new();
    let mut previous_tick = 0;
    for n in 1..=3 {
        for retired in &tokens {
            assert_eq!(
                host.get(&charter)
                    .bearer_auth(retired)
                    .send()
                    .await?
                    .status(),
                StatusCode::UNAUTHORIZED
            );
        }
        assert!(
            !folder
                .join(format!("join-g{}-{}.json", n + 1, slots[0]))
                .exists()
        );
        for slot in slots {
            let actor = format!("g{n}-{slot}");
            let file = fs::read_to_string(folder.join(format!("join-{actor}.json")))?;
            assert!(!file.contains(&operator) && !file.contains(&observer));
            let invite: Value = serde_json::from_str(&file)?;
            assert_eq!(invite["actor"], actor);
            let auth = invite["headers"]["Authorization"]
                .as_str()
                .unwrap()
                .strip_prefix("Bearer ")
                .unwrap();
            assert!(tokens.insert(auth.to_owned()));
            let client = Client::builder().no_proxy().build()?;
            assert_eq!(
                change(auth, n + 1).send().await?.status(),
                StatusCode::UNAUTHORIZED
            );
            let inbox: Value = client
                .get(format!("{base}/v1/inbox"))
                .bearer_auth(auth)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(inbox["messages"], json!([]));
            assert_eq!(inbox["last_id"], 0);
            assert_eq!(inbox["plans"], json!([]));
            let frame: Value = client
                .post(format!("{base}/v1/observe"))
                .bearer_auth(auth)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            assert_eq!(frame["actor"], actor);
            assert_eq!(frame["nearby"], json!([]));
            assert!(frame.get("positions").is_none());
            if n == 1 && slot == slots[0] {
                let plan = json!({"id":1,"at":120,"action":{"kind":"wait"}});
                client
                    .post(format!("{base}/v1/actions"))
                    .bearer_auth(auth)
                    .json(&plan)
                    .send()
                    .await?
                    .error_for_status()?;
                let response: Value = change(&operator, 2).send().await?.json().await?;
                assert_eq!(response["error"], "pending_plans");
                client
                    .post(format!("{base}/v1/cancel"))
                    .bearer_auth(auth)
                    .json(&json!({"id":1}))
                    .send()
                    .await?
                    .error_for_status()?;
            }
        }
        if n == 3 {
            break;
        }
        let next: Value = change(&operator, n + 1)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(next["generation"], n + 1);
        assert!(next["tick"].as_i64().unwrap() > previous_tick);
        previous_tick = next["tick"].as_i64().unwrap();
        assert_eq!(
            change(&operator, n + 1).send().await?.status(),
            StatusCode::CONFLICT
        );
        let snapshot: Value = host
            .get(&watch)
            .bearer_auth(&observer)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(snapshot["generation"], n + 1);
        assert_eq!(snapshot["active_actors"], next["actors"]);
        assert!(!snapshot.to_string().contains(&operator));
    }
    assert_eq!(tokens.len(), 12);
    Ok(())
}

#[tokio::test]
async fn growth_replaces_clients_and_keeps_the_observer_separate() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let keys = dir.path().join("keys");
    let folder = keys.join("world-field");
    let limits: Limits = serde_json::from_str(include_str!("../examples/growth-limits.json"))?;
    let rt = Runtime::growth(dir.path(), "field", 4).await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let trial = three_groups(&base, &folder, ["ash", "beech", "cedar", "elm"]);
    tokio::select! {
        biased;
        result=serve_with_limits(listener,rt,&keys,limits)=>{result?;panic!("early exit")},
        result=timeout(Duration::from_secs(25),trial)=>result??,
    }
    Ok(())
}

#[tokio::test]
async fn host_can_replace_four_clients_twice_without_restarting() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let keys = dir.path().join("keys");
    let folder = keys.join("world-trial");
    let limits: Limits = serde_json::from_str(include_str!("../examples/lineage-limits.json"))?;
    let rt = Runtime::lineage(dir.path(), "trial", 4).await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::select! {
        biased;
        result=serve_with_limits(listener,rt,&keys,limits)=>{result?;panic!("early exit")},
        result=timeout(Duration::from_secs(25),three_groups(&base,&folder,["iris","jade","kite","lark"]))=>result??,
    }
    let rt = Runtime::lineage(dir.path(), "trial", 4).await?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1/charter", listener.local_addr()?);
    let client = Client::builder().no_proxy().build()?;
    tokio::select! {
        biased;
        result=serve_with_limits(listener,rt,&keys,limits)=>{result?;panic!("early exit")},
        result=async {
            for n in 1..=3 {
                let key=fs::read_to_string(folder.join(format!("actor-g{n}-iris.key")))?;
                let code=client.get(&url).bearer_auth(key).send().await?.status();
                assert_eq!(code,if n==3 { StatusCode::OK } else {StatusCode::UNAUTHORIZED});
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        }=>result?,
    }
    Ok(())
}

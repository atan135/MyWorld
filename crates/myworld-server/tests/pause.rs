use myworld_server::{Limits, Result, Runtime, serve_with_limits};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

async fn check(root: &Path, addr: &str, round: usize) -> Result<()> {
    let keys = root.join("world-lab");
    while !keys.join("observer.html").exists() {
        sleep(Duration::from_millis(5)).await;
    }
    let client = Client::builder().no_proxy().build()?;
    let observer = fs::read_to_string(keys.join("observer.key"))?;
    let actor = fs::read_to_string(keys.join("actor-atlas.key"))?;
    let inbox = || client.get(format!("{addr}/v1/inbox")).bearer_auth(&actor);
    let watch = || {
        client
            .get(format!("{addr}/watch/frames/latest"))
            .bearer_auth(&observer)
    };
    let plan = json!({"id":1,"at":2,"action":{"kind":"move","dx":1,"dy":0}});
    let submit = || {
        client
            .post(format!("{addr}/v1/actions"))
            .bearer_auth(&actor)
            .json(&plan)
    };
    if round == 0 {
        let body: Value = submit().send().await?.error_for_status()?.json().await?;
        assert_eq!(body["status"], "queued");
    }
    if round < 2 {
        let frame: Value = loop {
            let frame: Value = watch().send().await?.error_for_status()?.json().await?;
            if !frame["pause"].is_null() {
                break frame;
            }
            sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(frame["tick"], 1);
        assert_eq!(
            frame["pause"],
            json!({"reason":"history_frames","limit":2,"failed_tick":2})
        );
        assert_eq!(frame["frames"][1]["positions"]["atlas"]["x"], 12);
        assert_eq!(
            frame["frames"][1]["positions"].as_object().unwrap().len(),
            4
        );
        for path in ["observe", "ack", "actions", "cancel"] {
            let payload = match path {
                "ack" => json!({"tick":0}),
                "cancel" => json!({"id":1}),
                _ => plan.clone(),
            };
            let res = client
                .post(format!("{addr}/v1/{path}"))
                .bearer_auth(&actor)
                .json(&payload)
                .send()
                .await?;
            assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(res.json::<Value>().await?, json!({"error":"world_paused"}));
        }
        let body: Value = inbox().send().await?.error_for_status()?.json().await?;
        assert_eq!(body["paused"], true);
        assert_eq!(body["plans"][0]["status"], "queued");
        assert!(body.get("pause").is_none());
        let charter: Value = client
            .get(format!("{addr}/v1/charter"))
            .bearer_auth(&actor)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        assert_eq!(charter["paused"], true);
        assert_eq!(charter["tick_ms"], 500);
        assert!(!charter.to_string().contains("history_frames"));
        let after: Value = watch().send().await?.json().await?;
        assert_eq!(after, frame);
    } else {
        let frame: Value = watch().send().await?.error_for_status()?.json().await?;
        assert!(frame["pause"].is_null());
        assert_eq!(frame["frames"][2]["positions"]["atlas"]["x"], 13);
        let body: Value = submit().send().await?.error_for_status()?.json().await?;
        assert_eq!(body["status"], "settled");
        let body: Value = inbox().send().await?.json().await?;
        assert_eq!(body["plans"].as_array().unwrap().len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn paused_world_is_read_only_until_operator_raises_limit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for round in 0..3 {
        let world = Runtime::workshop(dir.path(), "lab", 4).await?;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = format!("http://{}", listener.local_addr()?);
        let limits = Limits {
            max_history_frames: Some(if round < 2 { 2 } else { 20 }),
            ..Limits::default()
        };
        tokio::select! {
            result=serve_with_limits(listener,world,dir.path(),limits)=>{result?;panic!("unexpected exit")},
            result=timeout(Duration::from_secs(10),check(dir.path(),&addr,round))=>result??,
        }
    }
    Ok(())
}

use myworld_genesis::{Provider, Result, Store, start};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::Duration,
};

#[test]
fn refuses_plaintext_remote_and_credential_urls() {
    for endpoint in [
        "http://example.invalid/chat",
        "https://user:pass@example.invalid/",
        "https://example.invalid/?key=test",
    ] {
        assert!(Provider::chat(endpoint, "model".into(), None).is_err());
    }
}

#[test]
fn chat_feedback_reaches_the_next_request_and_credentials_stay_out_of_storage() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/chat", listener.local_addr()?);
    let server = std::thread::spawn(move || {
        for (index, candidate) in include_str!("../examples/two.jsonl").lines().enumerate() {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0);
            }
            let headers = headers.to_lowercase();
            assert!(headers.starts_with("post /chat "));
            assert!(headers.contains("authorization: bearer local-test-only"));
            let n: usize = headers
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut data = vec![0; n];
            reader.read_exact(&mut data).unwrap();
            let body: Value = serde_json::from_slice(&data).unwrap();
            assert_eq!(body["model"], "test-model");
            let req: Value =
                serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            assert_eq!(req["attempt"], index + 1);
            if index == 1 {
                assert!(
                    req["previous"]["review"]["rejection"]
                        .as_str()
                        .unwrap()
                        .contains("expected 9, got 4")
                );
            }
            let response=json!({"choices":[{"message":{"content":candidate}}],"debug":"never-save-envelope"}).to_string();
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.len(),
                response
            )
            .unwrap();
        }
    });
    let dir = tempfile::tempdir()?;
    let mut store = Store::directory(dir.path(), "chat")?;
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(start(&mut store, || {
            let config = serde_json::from_str(include_str!("../examples/two.json"))?;
            Ok((
                config,
                Provider::chat(
                    &endpoint,
                    "test-model".into(),
                    Some("local-test-only".into()),
                )?,
            ))
        }))?;
    assert_eq!(result.attempts, 2);
    server.join().unwrap();
    let data = fs::read_to_string(dir.path().join("world-chat.json"))?;
    assert!(!data.contains("local-test-only"));
    assert!(!data.contains("never-save-envelope"));
    assert!(!data.contains(&endpoint));
    Ok(())
}

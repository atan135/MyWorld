use super::{Archive, MAX_CANDIDATE, Origin, Result};
use reqwest::{Client, Url, redirect::Policy as Redirect};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::time::Duration;

pub struct Provider(Source);

enum Source {
    Chat {
        url: Url,
        model: String,
        key: Option<String>,
        client: Client,
    },
    Replay(Vec<String>),
    Stdio(String),
}

impl Provider {
    pub fn replay(candidates: Vec<String>) -> Self {
        Self(Source::Replay(candidates))
    }
    pub fn stdio(label: String) -> Self {
        Self(Source::Stdio(label))
    }

    pub fn chat(endpoint: &str, model: String, key: Option<String>) -> Result<Self> {
        let url = Url::parse(endpoint).map_err(|_| "invalid chat endpoint")?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if !(url.scheme() == "https" || (local && url.scheme() == "http"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("chat endpoint requires HTTPS or loopback HTTP, without credentials, query or fragment".into());
        }
        let mut builder = Client::builder()
            .redirect(Redirect::none())
            .timeout(Duration::from_secs(90));
        if local {
            builder = builder.no_proxy();
        }
        let client = builder.build()?;
        Ok(Self(Source::Chat {
            url,
            model,
            key,
            client,
        }))
    }

    pub(crate) fn origin(&self) -> Origin {
        match &self.0 {
            Source::Stdio(label) => Origin::Stdio {
                label: label.clone(),
            },
            Source::Replay(_) => Origin::Replay,
            Source::Chat { model, .. } => Origin::Chat {
                model: model.clone(),
            },
        }
    }

    pub(crate) async fn generate(&mut self, archive: &Archive) -> Result<String> {
        match &self.0 {
            Source::Replay(candidates) => candidates
                .get(archive.attempts().len())
                .cloned()
                .ok_or_else(|| "replay input exhausted".into()),
            Source::Stdio(_) => {
                let mut out = std::io::stdout().lock();
                writeln!(out, "{}", archive.request()?)?;
                out.flush()?;
                let mut line = String::new();
                let mut input = std::io::stdin().lock().take(MAX_CANDIDATE as u64 + 2);
                if input.read_line(&mut line)? == 0 {
                    return Err("configurator disconnected; archive is resumable".into());
                }
                Ok(line.trim_end_matches(['\r', '\n']).to_owned())
            }
            Source::Chat {
                url,
                model,
                key,
                client,
            } => {
                let mut request = archive.request()?;
                let instructions = request["context"]
                    .as_object_mut()
                    .unwrap()
                    .remove("instructions");
                let mut http = client.post(url.clone()).json(&json!({
                    "model":model,
                    "messages":[
                        {"role":"system","content":instructions},
                        {"role":"user","content":request.to_string()}
                    ]
                }));
                if let Some(token) = key {
                    http = http.bearer_auth(token);
                }
                let mut response = http.send().await.map_err(|_| "chat transport failed")?;
                if !response.status().is_success() {
                    return Err(format!("chat endpoint returned HTTP {}", response.status()).into());
                }
                let mut data = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| "chat response interrupted")?
                {
                    if data.len() + chunk.len() > 2 * 1024 * 1024 {
                        return Err("chat response exceeds 2 MiB".into());
                    }
                    data.extend_from_slice(&chunk);
                }
                let body: Value =
                    serde_json::from_slice(&data).map_err(|_| "invalid chat envelope")?;
                body.pointer("/choices/0/message/content")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| "missing chat message content".into())
            }
        }
    }
}

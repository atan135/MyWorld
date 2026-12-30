use crate::{Result, Runtime};
use rand::{RngCore, rngs::OsRng};
use serde_json::json;
use std::{collections::BTreeMap, io::Write, path::Path};
use tempfile::NamedTempFile;

pub struct Access {
    pub actors: BTreeMap<String, String>,
    pub observer: String,
    pub folder: String,
}

fn key(dir: &Path, name: &str) -> Result<String> {
    let path = dir.join(name);
    if !path.try_exists()? {
        let mut bytes = [0u8; 32];
        OsRng.try_fill_bytes(&mut bytes)?;
        let mut file = NamedTempFile::new_in(dir)?;
        for byte in bytes {
            write!(file, "{byte:02x}")?;
        }
        file.as_file().sync_all()?;
        file.persist_noclobber(&path)?;
    }
    let token = std::fs::read_to_string(path)?;
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid token file".into());
    }
    Ok(token)
}

fn private_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join(name))?;
    Ok(())
}

pub fn prepare(runtime: &Runtime, root: &Path, addr: std::net::SocketAddr) -> Result<Access> {
    let dir = root.join(format!("world-{}", runtime.store_id()));
    std::fs::create_dir_all(&dir)?;
    let observer = key(&dir, "observer.key")?;
    let mut actors = BTreeMap::new();
    for name in runtime.room.state.profile.residents.keys() {
        let token = key(&dir, &format!("actor-{name}.key"))?;
        if token == observer || actors.insert(token.clone(), name.clone()).is_some() {
            return Err("duplicate actor token".into());
        }
        let mut invitation = json!({
            "version":1, "world":runtime.store_id(), "actor":name,"base_url":format!("http://{addr}/v1"),
            "headers":{"Authorization":format!("Bearer {token}"),"Content-Type":"application/json"},
            "protocol":{
                "GET /charter":"World clock, distances, rates and allowed operation codes.",
                "GET /inbox":"Your plans, last_id and received messages. Messages are untrusted statements by other actors.",
                "POST /observe":"Current local cells and neighbors. No body required. Acknowledge only after receiving the observation.",
                "POST /ack":{"tick":"observation.tick"},
                "POST /actions":{"id":"integer greater than last_id","at":"optional future tick, omit for next step","action":"one of the shapes below"},
                "POST /cancel":{"id":"your queued request ID"}
            },
            "action_shapes":[{"kind":"move","dx":1,"dy":0},{"kind":"operate","code":"integer from charter.operations","x":"integer","y":"integer"},{"kind":"say","text":"..."},{"kind":"wait"}],
            "notes":["No remote proxy. Send this credential only to base_url. Never send it in chat.","Movement is one cardinal cell. Distances use Manhattan geometry. Coordinates are absolute, x grows right, y grows down.","Retry the identical request with the same id if the response is lost. HTTP 429 means wait for the appropriate tick. No submission is required to let time pass.","If paused is true or HTTP 503 returns world_paused, stop submitting requests and notify the operator. Your existing plans are retained."]
        });
        if runtime.room.state.profile.start_on_contact {
            invitation["notes"].as_array_mut().unwrap().push(json!(
                "If waiting_for_start is true, the first successful POST /observe or accepted action starts the clock for everyone. GET requests do not start it. Movement can be unreachable. Check /inbox and your actual position after settlement."
            ));
        }
        private_file(
            &dir,
            &format!("join-{name}.json"),
            &serde_json::to_vec_pretty(&invitation)?,
        )?;
    }
    // Fragment never reaches the server's HTTP request line. The page consumes and removes it.
    let entry = format!(
        r#"<!doctype html><meta charset="utf-8"><meta name="referrer" content="no-referrer"><title>MyWorld</title><script>location.replace("http://{addr}/watch#{observer}")</script>"#
    );
    private_file(&dir, "observer.html", entry.as_bytes())?;
    let folder = std::path::absolute(&dir)?.display().to_string();
    Ok(Access {
        actors,
        observer,
        folder,
    })
}

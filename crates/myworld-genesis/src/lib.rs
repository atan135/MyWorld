//! Generate and screen world definitions before starting a live world.
#![forbid(unsafe_code)]

mod provider;
mod screen;
mod store;
mod unique;

use myworld_core::rules::{Operators, RuleEngine};
pub use provider::Provider;
pub use screen::{Cell, Grid, Policy, Probe, Review, Trial};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub use store::{CREATE_GENESIS, Store};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_CANDIDATE: usize = 256 * 1024;
const INSTRUCTIONS: &str = include_str!("configurator.txt");

/// Public label only. Never serialize credentials, URLs, paths or provider responses.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Origin {
    Chat { model: String },
    Stdio { label: String },
    Replay,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    protocol: u32,
    engine: String,
    world_id: String,
    origin: Origin,
    policy: Policy,
    instructions: String,
    operators: Vec<Value>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub candidate: String,
    pub review: Review,
}

/// The first passing candidate is final. Every previous response remains available for replay.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    context: Context,
    attempts: Vec<Attempt>,
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("world ID must contain 1..96 ASCII letters, digits, '-' or '_'".into());
    }
    Ok(())
}

impl Archive {
    pub fn new(id: &str, policy: Policy, origin: Origin) -> Result<Self> {
        validate_id(id)?;
        policy.validate()?;
        if serde_json::to_vec(&policy)?.len() > 256 * 1024 {
            return Err("policy too large".into());
        }
        if let Origin::Chat { model: label } | Origin::Stdio { label } = &origin
            && (label.trim().is_empty() || label.len() > 128 || label.chars().any(char::is_control))
        {
            return Err("invalid model or configurator label".into());
        }
        let operators = Operators::default()
            .signatures()
            .map(|(op, inputs, output)| json!({"op":op, "inputs":inputs, "output":output}))
            .collect();
        let context = Context {
            protocol: 1,
            engine: env!("CARGO_PKG_VERSION").into(),
            world_id: id.into(),
            origin,
            policy,
            instructions: INSTRUCTIONS.replace("\r\n", "\n"),
            operators,
        };
        Ok(Self {
            context,
            attempts: vec![],
        })
    }

    pub fn id(&self) -> &str {
        &self.context.world_id
    }
    pub fn attempts(&self) -> &[Attempt] {
        &self.attempts
    }
    pub fn accepted(&self) -> bool {
        self.attempts
            .last()
            .is_some_and(|a| a.review.rejection.is_none())
    }
    pub fn pending(&self) -> bool {
        !self.accepted() && self.attempts.len() < self.context.policy.max_attempts
    }

    pub fn request(&self) -> Result<Value> {
        if !self.pending() {
            return Err("generation already finished".into());
        }
        Ok(json!({
            "context": &self.context,
            "attempt": self.attempts.len()+1,
            "previous": self.attempts.last()
        }))
    }

    pub fn submit(&mut self, candidate: String) -> Result<()> {
        if !self.pending() {
            return Err("generation already finished".into());
        }
        if candidate.len() > MAX_CANDIDATE {
            return Err("candidate exceeds 256 KiB".into());
        }
        let review = self
            .context
            .policy
            .screen(&candidate, &Operators::default());
        self.attempts.push(Attempt { candidate, review });
        Ok(())
    }

    /// Re-run the original inputs without any configurator. Never trust a cached 'accepted' flag.
    pub fn verify(&self, expected_id: &str) -> Result<()> {
        let mut replay = Self::new(
            expected_id,
            self.context.policy.clone(),
            self.context.origin.clone(),
        )?;
        if replay.context != self.context {
            return Err("archive ID, engine, instructions or operator catalog mismatch".into());
        }
        for (i, attempt) in self.attempts.iter().enumerate() {
            replay.submit(attempt.candidate.clone())?;
            if replay.attempts[i].review != attempt.review {
                return Err(format!("screening mismatch at attempt {}", i + 1).into());
            }
        }
        Ok(())
    }

    pub fn initial(&self, id: &str) -> Result<RuleEngine> {
        self.verify(id)?;
        self.compile_accepted()
    }

    fn compile_accepted(&self) -> Result<RuleEngine> {
        if !self.accepted() {
            return Err("no accepted candidate".into());
        }
        let source = &self.attempts.last().expect("accepted candidate").candidate;
        Ok(RuleEngine::from_json(source, &Operators::default())?)
    }
}

pub struct Startup {
    pub engine: RuleEngine,
    pub attempts: usize,
    pub restored: bool,
}

/// Open storage before constructing a provider. A completed world needs no model or policy file.
pub async fn start(
    store: &mut Store,
    create: impl FnOnce() -> Result<(Policy, Provider)>,
) -> Result<Startup> {
    let existing = store.read().await?;
    if let Some(a) = &existing {
        if a.accepted() {
            let engine = store.restore(a).await?;
            return Ok(Startup {
                engine,
                attempts: a.attempts.len(),
                restored: true,
            });
        }
        if !a.pending() {
            return Err("screening exhausted; choose a new world ID".into());
        }
    }
    let (policy, mut provider) = create()?;
    let fresh = Archive::new(store.id(), policy, provider.origin())?;
    let mut archive = if let Some(a) = existing {
        if a.context != fresh.context {
            return Err("unfinished creation has a different policy or provider".into());
        }
        a
    } else {
        store.persist(&fresh, true).await?;
        fresh
    };
    while archive.pending() {
        let candidate = provider.generate(&archive).await?;
        archive.submit(candidate)?;
        store.persist(&archive, false).await?;
    }
    if !archive.accepted() {
        return Err("no candidate passed; rejected attempts archived".into());
    }
    Ok(Startup {
        engine: archive.compile_accepted()?,
        attempts: archive.attempts.len(),
        restored: false,
    })
}

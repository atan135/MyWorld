use crate::Result;
use crate::history::History;
use myworld_core::{
    EntityId, Position,
    rules::{Operators, RuleEngine},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const HISTORY: usize = 64;
const MAIL: usize = 32;
const MAX_TEXT: usize = 512;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub tick_ms: u64,
    pub view: u32,
    pub hearing: u32,
    pub reach: u32,
    pub observe_gap: i64,
    pub action_gap: i64,
    pub speech_gap: i64,
    pub horizon: i64,
    #[serde(default)]
    pub action_conflict: Conflict,
    pub residents: BTreeMap<String, Position>,
    pub operations: Vec<Operation>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    #[default]
    Cancel,
    Priority,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub code: u32,
    #[serde(default)]
    pub priority: i32,
    pub transitions: Vec<[u8; 2]>,
}

impl Profile {
    pub(crate) fn validate(&self, engine: &RuleEngine) -> Result<()> {
        if !(20..=3_600_000).contains(&self.tick_ms)
            || !(1..=1024).contains(&self.horizon)
            || [self.view, self.hearing, self.reach]
                .iter()
                .any(|n| *n > 64)
            || [self.observe_gap, self.action_gap, self.speech_gap]
                .iter()
                .any(|n| !(1..=65536).contains(n))
            || !(1..=512).contains(&self.residents.len())
        {
            return Err("invalid profile limits".into());
        }
        for (name, pos) in &self.residents {
            if name.is_empty()
                || name.len() > 48
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                || engine.world().cell(*pos).is_none()
            {
                return Err("invalid resident or starting position".into());
            }
        }
        let mut ops = BTreeSet::new();
        for op in &self.operations {
            let mut sources = BTreeSet::new();
            if !ops.insert(op.code)
                || op.transitions.is_empty()
                || op
                    .transitions
                    .iter()
                    .any(|[from, _]| !sources.insert(*from))
            {
                return Err("duplicate operation or invalid transition".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Move { dx: i32, dy: i32 },
    Operate { code: u32, x: i32, y: i32 },
    Say { text: String },
    Wait {},
}

impl Action {
    fn speech(&self) -> bool {
        matches!(self, Self::Say { .. })
    }
    fn valid(&self, p: &Profile) -> bool {
        match self {
            Self::Move { dx, dy } => dx.unsigned_abs().saturating_add(dy.unsigned_abs()) == 1,
            Self::Operate { code, .. } => p.operations.iter().any(|o| o.code == *code),
            Self::Say { text } => {
                !text.trim().is_empty() && text.len() <= MAX_TEXT && !text.contains('\0')
            }
            Self::Wait {} => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: u64,
    pub at: Option<i64>,
    pub action: Action,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Status {
    Queued,
    Cancelled,
    Settled,
    Unreachable,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    request: Request,
    tick: i64,
    status: Status,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    tick: i64,
    from: String,
    text: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Resident {
    entity: EntityId,
    last_id: u64,
    observed: Option<i64>,
    #[serde(default)]
    confirmed: Option<i64>,
    acted: Option<i64>,
    spoke: Option<i64>,
    plans: VecDeque<Plan>,
    messages: VecDeque<Message>,
}

impl Resident {
    fn prune(&mut self) {
        // Keep receipts in completion order, including old reservations that only just ran.
        let plans = self.plans.make_contiguous();
        plans.sort_by_key(|p| p.status == Status::Queued);
        let completed = plans.partition_point(|p| p.status != Status::Queued);
        self.plans.drain(..completed.saturating_sub(HISTORY));
    }

    fn submit(&mut self, profile: &Profile, now: i64, request: Request) -> Response {
        if let Some(p) = self.plans.iter().find(|p| p.request.id == request.id) {
            return if p.request == request {
                Ok((json!(p), false))
            } else {
                Err("id_conflict")
            };
        }
        if request.id <= self.last_id || request.id > i64::MAX as u64 {
            return Err("stale_id");
        }
        if !request.action.valid(profile) {
            return Err("invalid_action");
        }
        let tick = request.at.unwrap_or(now.saturating_add(1));
        if tick <= now || tick > now.saturating_add(profile.horizon) {
            return Err("outside_window");
        }
        let speech = request.action.speech();
        let (last, gap) = if speech {
            (self.spoke, profile.speech_gap)
        } else {
            (self.acted, profile.action_gap)
        };
        if last.is_some_and(|t| tick - t < gap)
            || self.plans.iter().any(|p| {
                p.status == Status::Queued
                    && p.request.action.speech() == speech
                    && tick.abs_diff(p.tick) < gap as u64
            })
        {
            return Err("frequency");
        }
        self.last_id = request.id;
        let plan = Plan {
            request,
            tick,
            status: Status::Queued,
        };
        let reply = json!(plan);
        self.plans.push_back(plan);
        Ok((reply, true))
    }

    fn cancel(&mut self, id: u64) -> Response {
        let p = self
            .plans
            .iter_mut()
            .find(|p| p.request.id == id)
            .ok_or("unknown_id")?;
        match p.status {
            Status::Cancelled => return Ok((json!(p), false)),
            Status::Queued => p.status = Status::Cancelled,
            _ => return Err("already_settled"),
        }
        let reply = json!(p);
        self.prune();
        Ok((reply, true))
    }
}

/// This entire record stays on the server. Client projections are constructed separately.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct State {
    version: u32,
    world: String,
    pub revision: i64,
    pub tick: i64,
    pub profile: Profile,
    residents: BTreeMap<String, Resident>,
    #[serde(default)]
    pub history: History,
}

pub(crate) struct Room {
    pub engine: RuleEngine,
    pub state: State,
}

fn distance(p: Position, q: Position) -> u32 {
    p.x.abs_diff(q.x).saturating_add(p.y.abs_diff(q.y))
}

pub(crate) enum Command {
    Charter,
    Observe,
    Inbox,
    Submit(Request),
    Cancel(u64),
    Confirm(i64),
}

pub(crate) type Response = std::result::Result<(Value, bool), &'static str>;

impl Room {
    pub fn fresh(id: &str, engine: RuleEngine, profile: Profile) -> Result<Self> {
        if engine.world().tick() != 0 {
            return Err("checkpoint has no matching runtime".into());
        }
        profile.validate(&engine)?;
        let mut world = engine.into_world();
        let mut residents = BTreeMap::new();
        for (name, position) in &profile.residents {
            let entity = world.spawn()?;
            world.set_position(entity, *position)?;
            residents.insert(
                name.clone(),
                Resident {
                    entity,
                    last_id: 0,
                    observed: None,
                    confirmed: None,
                    acted: None,
                    spoke: None,
                    plans: VecDeque::new(),
                    messages: VecDeque::new(),
                },
            );
        }
        let engine = RuleEngine::resume(world, &Operators::default())?;
        let mut room = Self {
            engine,
            state: State {
                version: 1,
                world: id.to_owned(),
                revision: 0,
                tick: 0,
                profile,
                residents,
                history: History::default(),
            },
        };
        room.record(vec![]);
        Ok(room)
    }

    pub fn restore(id: &str, engine: RuleEngine, profile: &Profile, state: State) -> Result<Self> {
        profile.validate(&engine)?;
        if state.version != 1
            || state.world != id
            || state.revision < 0
            || state.tick != engine.world().tick()
            || state.profile != *profile
            || state.residents.keys().ne(profile.residents.keys())
        {
            return Err("world, profile or checkpoint mismatch".into());
        }
        let mut ids = BTreeSet::new();
        for r in state.residents.values() {
            if !ids.insert(r.entity)
                || engine.world().position(r.entity).is_none()
                || [r.observed, r.acted, r.spoke]
                    .into_iter()
                    .flatten()
                    .any(|t| !(0..=state.tick).contains(&t))
                || r.messages.len() > MAIL
                || r.plans.iter().any(|p| {
                    !p.request.action.valid(profile)
                        || p.request.id > r.last_id
                        || (p.status == Status::Queued
                            && (p.tick <= state.tick
                                || p.tick > state.tick.saturating_add(profile.horizon)))
                })
            {
                return Err("invalid resident or plan in checkpoint".into());
            }
        }
        let mut room = Self { engine, state };
        if room.state.history.frames.is_empty() {
            // Older checkpoints never recorded observations. Start at the restored step.
            room.record(vec![]);
        }
        room.state.history.validate(
            room.state.tick,
            room.engine.world().cells(),
            &room.positions(),
        )?;
        Ok(room)
    }

    fn positions(&self) -> BTreeMap<String, Position> {
        self.state
            .residents
            .iter()
            .map(|(n, r)| (n.clone(), self.engine.world().position(r.entity).unwrap()))
            .collect()
    }
    fn record(&mut self, events: Vec<Value>) {
        let positions = self.positions();
        self.state.history.push(
            self.state.tick,
            self.engine.world().cells(),
            positions,
            events,
        );
        let first = self.state.history.first;
        let frame = self.state.history.current();
        for (actor, resident) in &self.state.residents {
            if let Some(tick) = resident.observed.filter(|t| *t >= first) {
                frame
                    .last_view
                    .insert(actor.clone(), (tick, resident.confirmed == Some(tick)));
            }
        }
    }

    pub fn handle(&mut self, name: &str, command: Command) -> Response {
        let p = &self.state.profile;
        let now = self.state.tick;
        let resident = self.state.residents.get_mut(name).ok_or("unauthorized")?;
        match command {
            Command::Charter => Ok((
                json!({
                    "version":1,"world":self.state.world,"actor":name,"tick":now,"tick_ms":p.tick_ms,
                    "distance":"manhattan","view":p.view,"hearing":p.hearing,"reach":p.reach,
                    "observe_gap":p.observe_gap,"action_gap":p.action_gap,"speech_gap":p.speech_gap,
                    "horizon":p.horizon,"message_bytes":MAX_TEXT,"history_limit":HISTORY,"mail_limit":MAIL,
                    "operations":p.operations.iter().map(|o|o.code).collect::<Vec<_>>(),
                    "actions":{"move":["dx","dy"],"operate":["code","x","y"],"say":["text"],"wait":[]}
                }),
                false,
            )),
            Command::Inbox => Ok((
                json!({"tick":now,"last_id":resident.last_id,"plans":resident.plans,"messages":resident.messages}),
                false,
            )),
            Command::Submit(request) => {
                let (reply, dirty) = resident.submit(p, now, request)?;
                if dirty {
                    self.state
                        .history
                        .current()
                        .events
                        .push(json!({"actor":name,"kind":"queued","plan":reply}));
                }
                Ok((reply, dirty))
            }
            Command::Cancel(id) => {
                let (reply, dirty) = resident.cancel(id)?;
                if dirty {
                    self.state
                        .history
                        .current()
                        .events
                        .push(json!({"actor":name,"kind":"cancelled","plan":reply}));
                }
                Ok((reply, dirty))
            }
            Command::Confirm(tick) => {
                if resident.observed != Some(tick) {
                    return Err("unknown_observation");
                }
                let changed = resident.confirmed != Some(tick);
                if changed {
                    resident.confirmed = Some(tick);
                    self.state
                        .history
                        .current()
                        .last_view
                        .insert(name.to_owned(), (tick, true));
                    self.state
                        .history
                        .current()
                        .events
                        .push(json!({"actor":name,"kind":"confirmed","observation":tick}));
                }
                Ok((json!({"confirmed":tick}), changed))
            }
            Command::Observe => {
                if resident.observed.is_some_and(|t| now - t < p.observe_gap) {
                    return Err("frequency");
                }
                resident.observed = Some(now);
                let world = self.engine.world();
                let center = world.position(resident.entity).unwrap();
                let mut cells = Vec::new();
                let radius = p.view as i32;
                for y in (center.y - radius).max(0)..=center.y.saturating_add(radius) {
                    for x in (center.x - radius).max(0)..=center.x.saturating_add(radius) {
                        let pos = Position { x, y };
                        if distance(center, pos) <= p.view
                            && let Some(state) = world.cell(pos)
                        {
                            cells.push(json!({"x":x,"y":y,"state":state}))
                        }
                    }
                }
                let nearby: Vec<_> = self
                    .state
                    .residents
                    .iter()
                    .filter_map(|(other, r)| {
                        let at = world.position(r.entity)?;
                        (other != name && distance(center, at) <= p.view)
                            .then(|| json!({"actor":other,"position":at}))
                    })
                    .collect();
                let view = json!({"tick":now,"actor":name,"position":center,"cells":cells,"nearby":nearby});
                let frame = self.state.history.current();
                frame.last_view.insert(name.to_owned(), (now, false));
                frame.views.insert(name.to_string(), view.clone());
                frame.events.push(json!({"actor":name,"kind":"observe"}));
                Ok((view, true))
            }
        }
    }

    /// Work only against step-start positions and cells until every eligible action is collected.
    pub fn step(&mut self) -> Result<()> {
        let tick = self.state.tick.checked_add(1).ok_or("tick overflow")?;
        let p = &self.state.profile;
        let world = self.engine.world();
        let positions: BTreeMap<_, _> = self
            .state
            .residents
            .iter()
            .map(|(n, r)| (n.clone(), world.position(r.entity).unwrap()))
            .collect();
        let mut moves = Vec::new();
        let mut writes = BTreeMap::new();
        let mut speech = Vec::new();
        let mut events = Vec::new();
        for (name, r) in &mut self.state.residents {
            let origin = positions[name];
            for plan in &mut r.plans {
                if plan.status != Status::Queued || plan.tick != tick {
                    continue;
                }
                let action = &plan.request.action;
                if action.speech() {
                    r.spoke = Some(tick)
                } else {
                    r.acted = Some(tick)
                }
                // Hidden preconditions and collisions do not leak through operation receipts.
                plan.status = Status::Settled;
                match action {
                    Action::Wait {} => {}
                    Action::Say { text } => speech.push((name.clone(), text.clone())),
                    Action::Move { dx, dy } => {
                        let dest = Position {
                            x: origin.x.saturating_add(*dx),
                            y: origin.y.saturating_add(*dy),
                        };
                        if world.cell(dest).is_some() {
                            moves.push((r.entity, dest))
                        } else {
                            plan.status = Status::Unreachable
                        }
                    }
                    Action::Operate { code, x, y } => {
                        let dest = Position { x: *x, y: *y };
                        let op = p.operations.iter().find(|o| o.code == *code).unwrap();
                        if distance(origin, dest) > p.reach || world.cell(dest).is_none() {
                            plan.status = Status::Unreachable;
                        } else if let Some([_, new]) = op
                            .transitions
                            .iter()
                            .find(|[from, _]| Some(*from) == world.cell(dest))
                        {
                            // Resident names are visited in stable order, breaking priority ties.
                            writes
                                .entry((*x, *y))
                                .and_modify(|winner: &mut Option<(i32, u8)>| {
                                    match p.action_conflict {
                                        Conflict::Cancel => *winner = None,
                                        Conflict::Priority => {
                                            if winner.is_some_and(|(rank, _)| op.priority > rank) {
                                                *winner = Some((op.priority, *new));
                                            }
                                        }
                                    }
                                })
                                .or_insert(Some((op.priority, *new)));
                        }
                    }
                }
                events.push(json!({"actor":name,"kind":"result","plan":plan}));
            }
            if r.acted == Some(tick) || r.spoke == Some(tick) {
                r.prune();
            }
        }
        for (from, text) in speech {
            for (name, r) in &mut self.state.residents {
                if name != &from && distance(positions[&from], positions[name]) <= p.hearing {
                    events.push(json!({"actor":name,"kind":"message","from":from,"text":text}));
                    if r.messages.len() >= MAIL {
                        r.messages.pop_front();
                    }
                    r.messages.push_back(Message {
                        tick,
                        from: from.clone(),
                        text: text.clone(),
                    });
                }
            }
        }
        for (id, pos) in moves {
            self.engine.set_position(id, pos)?;
        }
        for ((x, y), value) in writes {
            if let Some((_, new)) = value {
                self.engine.set_cell(Position { x, y }, new)?;
            }
        }
        self.engine.step()?;
        self.state.tick = tick;
        self.record(events);
        Ok(())
    }
}

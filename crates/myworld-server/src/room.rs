use crate::Result;
use crate::history::History;
use crate::limits::{Limits, Pause, Resource};
use myworld_core::{
    EntityId, Kind, Position, Record,
    Value::Int,
    World,
    rules::{BudgetKind, Operators, RuleEngine, RuleError},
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
    /// At enrollment, initialize this ECS component from the spawn coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn_position: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub blocked_states: BTreeSet<u8>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_on_contact: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generations: bool,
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
    fn roster(&self, generation: Option<u32>) -> BTreeMap<String, Position> {
        self.residents
            .iter()
            .map(|(name, &pos)| {
                (
                    match generation {
                        Some(n) => format!("g{n}-{name}"),
                        None => name.clone(),
                    },
                    pos,
                )
            })
            .collect()
    }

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
        if let Some(name) = &self.spawn_position {
            let schema = engine
                .world()
                .table(name)
                .ok_or("missing spawn component")?
                .schema();
            if schema.version != 1
                || schema.fields.len() != 2
                || !["last_x", "last_y"].iter().all(|key| {
                    schema
                        .fields
                        .iter()
                        .any(|field| field.name == *key && field.kind == Kind::Int)
                })
            {
                return Err("invalid spawn component".into());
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
    #[serde(skip)]
    edits: usize,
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

    fn submit(
        &mut self,
        profile: &Profile,
        now: i64,
        request: Request,
        max_edits: usize,
    ) -> Response {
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
        if self.edits >= max_edits {
            return Err("plan_edit_limit");
        }
        self.edits += 1;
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

    fn cancel(&mut self, id: u64, max_edits: usize) -> Response {
        let p = self
            .plans
            .iter_mut()
            .find(|p| p.request.id == id)
            .ok_or("unknown_id")?;
        match p.status {
            Status::Cancelled => return Ok((json!(p), false)),
            Status::Queued if self.edits >= max_edits => return Err("plan_edit_limit"),
            Status::Queued => p.status = Status::Cancelled,
            _ => return Err("already_settled"),
        }
        self.edits += 1;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u32>,
    residents: BTreeMap<String, Resident>,
    #[serde(default)]
    pub history: History,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause: Option<Pause>,
}

pub(crate) struct Room {
    pub engine: RuleEngine,
    pub state: State,
    pub limits: Limits,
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
    fn enroll(
        world: &mut World,
        profile: &Profile,
        generation: Option<u32>,
    ) -> Result<BTreeMap<String, Resident>> {
        let mut residents = BTreeMap::new();
        for (name, position) in profile.roster(generation) {
            let entity = world.spawn()?;
            world.set_position(entity, position)?;
            if let Some(component) = &profile.spawn_position {
                world.write(
                    entity,
                    component,
                    1,
                    Record::from([
                        ("last_x".into(), Int(position.x.into())),
                        ("last_y".into(), Int(position.y.into())),
                    ]),
                )?;
            }
            residents.insert(
                name,
                Resident {
                    entity,
                    last_id: 0,
                    observed: None,
                    confirmed: None,
                    acted: None,
                    spoke: None,
                    edits: 0,
                    plans: VecDeque::new(),
                    messages: VecDeque::new(),
                },
            );
        }
        Ok(residents)
    }

    pub fn fresh(id: &str, engine: RuleEngine, profile: Profile) -> Result<Self> {
        if engine.world().tick() != 0 {
            return Err("checkpoint has no matching runtime".into());
        }
        profile.validate(&engine)?;
        let mut world = engine.into_world();
        let generation = profile.generations.then_some(1);
        let residents = Self::enroll(&mut world, &profile, generation)?;
        let engine = RuleEngine::resume(world, &Operators::default())?;
        let mut room = Self {
            engine,
            limits: Limits::default(),
            state: State {
                version: 1,
                world: id.to_owned(),
                revision: 0,
                tick: 0,
                profile,
                generation,
                residents,
                history: History::default(),
                pause: None,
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
            || state
                .pause
                .is_some_and(|p| p.limit == 0 || state.tick.checked_add(1) != Some(p.failed_tick))
            || profile.generations != state.generation.is_some()
            || state
                .generation
                .is_some_and(|n| n == 0 || i64::from(n) - 1 > state.tick)
            || state
                .residents
                .keys()
                .ne(profile.roster(state.generation).keys())
        {
            return Err("world, profile or checkpoint mismatch".into());
        }
        let mut ids = BTreeSet::new();
        for r in state.residents.values() {
            if !ids.insert(r.entity)
                || engine.world().position(r.entity).is_none()
                || profile.spawn_position.as_ref().is_some_and(|name| {
                    engine
                        .world()
                        .table(name)
                        .and_then(|table| table.row(r.entity))
                        .is_none()
                })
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
        let mut room = Self {
            engine,
            state,
            limits: Limits::default(),
        };
        if room.state.history.frames.is_empty() {
            // Older checkpoints never recorded observations. Start at the restored step.
            room.record(vec![]);
        }
        if room.state.history.current().generation != room.state.generation {
            return Err("generation does not match history".into());
        }
        room.state.history.validate(
            room.state.tick,
            room.engine.world().cells(),
            &room.positions(),
        )?;
        // Recover the current step's edit counters even from pre-budget files.
        for event in &room.state.history.current().events {
            if matches!(event["kind"].as_str(), Some("queued" | "cancelled")) {
                let name = event["actor"].as_str().ok_or("missing edit actor")?;
                room.state
                    .residents
                    .get_mut(name)
                    .ok_or("unknown edit actor")?
                    .edits += 1;
            }
        }
        Ok(room)
    }

    pub fn actors(&self) -> impl Iterator<Item = &String> {
        self.state.residents.keys()
    }

    pub fn check_handoff(&self, generation: u32) -> std::result::Result<(), &'static str> {
        let current = self.state.generation.ok_or("generations_disabled")?;
        if current.checked_add(1) != Some(generation) {
            return Err("wrong_generation");
        }
        if self.state.pause.is_some() {
            return Err("world_paused");
        }
        if !self.contacted() {
            return Err("generation_unused");
        }
        if self
            .state
            .residents
            .values()
            .any(|r| r.plans.iter().any(|p| p.status == Status::Queued))
        {
            return Err("pending_plans");
        }
        Ok(())
    }

    /// Called only on an unpublished, freshly settled frame. Old observations
    /// and positions remain in the preceding frames, never in a new mailbox.
    pub fn replace_residents(&mut self, generation: u32) -> Result<()> {
        self.check_handoff(generation)?;
        let mut world = World::restore(self.engine.world().snapshot())?;
        for resident in self.state.residents.values() {
            world.despawn(resident.entity)?;
        }
        let residents = Self::enroll(&mut world, &self.state.profile, Some(generation))?;
        let engine = RuleEngine::resume(world, &Operators::default())?;
        let departed = self.actors().cloned().collect::<Vec<_>>();
        self.state.residents = residents;
        self.state.generation = Some(generation);
        self.engine = engine;
        let positions = self.positions();
        let frame = self.state.history.current();
        frame
            .events
            .push(json!({"kind":"generation","generation":generation,
            "departed":departed,"arrived":positions.keys().collect::<Vec<_>>() }));
        frame.positions = positions;
        frame.generation = Some(generation);
        frame.last_view.clear();
        Ok(())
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
        frame.generation = self.state.generation;
        for (actor, resident) in &self.state.residents {
            if let Some(tick) = resident.observed.filter(|t| *t >= first) {
                frame
                    .last_view
                    .insert(actor.clone(), (tick, resident.confirmed == Some(tick)));
            }
        }
    }

    fn contacted(&self) -> bool {
        self.state
            .residents
            .values()
            .any(|r| r.observed.is_some() || r.last_id != 0)
    }

    /// Observations and accepted requests are durable, including at tick zero.
    pub fn waiting(&self) -> bool {
        self.state.profile.start_on_contact && self.state.tick == 0 && !self.contacted()
    }

    pub fn handle(&mut self, name: &str, command: Command) -> Response {
        let p = &self.state.profile;
        let now = self.state.tick;
        let resident = self.state.residents.get_mut(name).ok_or("unauthorized")?;
        if self.state.pause.is_some() && !matches!(command, Command::Charter | Command::Inbox) {
            return Err("world_paused");
        }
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
                let (reply, dirty) =
                    resident.submit(p, now, request, self.limits.max_plan_edits)?;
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
                let (reply, dirty) = resident.cancel(id, self.limits.max_plan_edits)?;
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
                let world = self.engine.world();
                let center = world.position(resident.entity).unwrap();
                let mut cells = Vec::new();
                let used: usize = self
                    .state
                    .history
                    .current()
                    .views
                    .values()
                    .filter_map(|view| view.get("cells")?.as_array())
                    .map(Vec::len)
                    .sum();
                let available = self.limits.max_view_cells.saturating_sub(used);
                let radius = p.view as i32;
                for y in (center.y - radius).max(0)..=center.y.saturating_add(radius) {
                    for x in (center.x - radius).max(0)..=center.x.saturating_add(radius) {
                        let pos = Position { x, y };
                        if distance(center, pos) <= p.view
                            && let Some(state) = world.cell(pos)
                        {
                            if cells.len() >= available {
                                return Err("view_limit");
                            }
                            cells.push(json!({"x":x,"y":y,"state":state}))
                        }
                    }
                }
                resident.observed = Some(now);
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

    fn pause(&mut self, failed_tick: i64, reason: Resource) -> bool {
        let limit = self.limits.ceiling(reason);
        self.state.pause = Some(Pause {
            failed_tick,
            reason,
            limit,
        });
        eprintln!("World paused before tick {failed_tick}: {reason:?} limit {limit}");
        false
    }

    /// On a budget stop only the pause marker changes. Receipts and deliveries are
    /// published after the natural phase succeeds, never during planning.
    pub fn step(&mut self) -> Result<bool> {
        let tick = self.state.tick.checked_add(1).ok_or("tick overflow")?;
        if self
            .limits
            .max_history_frames
            .is_some_and(|n| (tick - self.state.history.first) as u64 >= n as u64)
        {
            return Ok(self.pause(tick, Resource::HistoryFrames));
        }
        let p = &self.state.profile;
        let world = self.engine.world();
        let positions = self.positions();
        let mut moves = Vec::new();
        let mut writes = BTreeMap::new();
        let mut deliveries = Vec::new();
        let mut due = Vec::new();
        for (name, r) in &self.state.residents {
            let origin = positions[name];
            for (index, plan) in r.plans.iter().enumerate() {
                if plan.status != Status::Queued || plan.tick != tick {
                    continue;
                }
                let action = &plan.request.action;
                // Hidden preconditions and collisions do not leak through operation receipts.
                let mut status = Status::Settled;
                match action {
                    Action::Wait {} => {}
                    Action::Say { text } => {
                        for (to, at) in &positions {
                            if to != name && distance(origin, *at) <= p.hearing {
                                if deliveries.len() >= self.limits.max_deliveries {
                                    return Ok(self.pause(tick, Resource::Deliveries));
                                }
                                deliveries.push((
                                    to.clone(),
                                    Message {
                                        tick,
                                        from: name.clone(),
                                        text: text.clone(),
                                    },
                                ));
                            }
                        }
                    }
                    Action::Move { dx, dy } => {
                        let dest = Position {
                            x: origin.x.saturating_add(*dx),
                            y: origin.y.saturating_add(*dy),
                        };
                        // All movers see the same start-of-step terrain, even when
                        // an operation changes their destination in this step.
                        if world
                            .cell(dest)
                            .is_some_and(|s| !p.blocked_states.contains(&s))
                        {
                            moves.push((r.entity, origin, dest))
                        } else {
                            status = Status::Unreachable
                        }
                    }
                    Action::Operate { code, x, y } => {
                        let dest = Position { x: *x, y: *y };
                        let op = p.operations.iter().find(|o| o.code == *code).unwrap();
                        if distance(origin, dest) > p.reach || world.cell(dest).is_none() {
                            status = Status::Unreachable;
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
                due.push((name.clone(), index, status));
            }
        }
        // The rule engine stages its own changes. Only actor edits need an undo log.
        let mut previous = Vec::new();
        for ((x, y), value) in writes {
            if let Some((_, new)) = value {
                let pos = Position { x, y };
                previous.push((
                    pos,
                    self.engine.world().cell(pos).expect("validated target"),
                ));
                self.engine.set_cell(pos, new)?;
            }
        }
        for &(id, _, dest) in &moves {
            self.engine.set_position(id, dest)?;
        }
        if let Err(error) = self.engine.step_with_budget(self.limits.budget()) {
            for (pos, value) in previous {
                self.engine.set_cell(pos, value)?;
            }
            for (id, origin, _) in moves {
                self.engine.set_position(id, origin)?;
            }
            let reason = match error {
                RuleError::Budget {
                    kind: BudgetKind::Work,
                    ..
                } => Resource::Work,
                RuleError::Budget {
                    kind: BudgetKind::Writes,
                    ..
                } => Resource::Writes,
                _ => return Err(error.into()),
            };
            return Ok(self.pause(tick, reason));
        }
        let mut events = Vec::new();
        for (name, index, status) in due {
            let r = self.state.residents.get_mut(&name).unwrap();
            let plan = &mut r.plans[index];
            if plan.request.action.speech() {
                r.spoke = Some(tick);
            } else {
                r.acted = Some(tick);
            }
            plan.status = status;
            events.push(json!({"actor":name,"kind":"result","plan":plan}));
        }
        for r in self.state.residents.values_mut() {
            r.edits = 0;
            if r.acted == Some(tick) || r.spoke == Some(tick) {
                r.prune();
            }
        }
        for (name, message) in deliveries {
            events.push(
                json!({"actor":name,"kind":"message","from":message.from,"text":message.text}),
            );
            let mailbox = &mut self.state.residents.get_mut(&name).unwrap().messages;
            if mailbox.len() >= MAIL {
                mailbox.pop_front();
            }
            mailbox.push_back(message);
        }
        self.state.pause = None;
        self.state.tick = tick;
        self.record(events);
        Ok(true)
    }
}

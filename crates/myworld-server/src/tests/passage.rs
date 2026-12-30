//! Controls for the passive response on a prebuilt, isolated wire.
use super::{
    Action, Limits, Operators, Position, Result, Room, RuleEngine, Runtime, Value, action, inbox,
    operate, view,
};
use crate::{isles, relay};
use serde_json::json;

fn experiment(connected: bool) -> Result<Room> {
    let mut profile = relay::profile(2)?;
    profile.residents =
        isles::profile_for(2, 500, &[("walker", 0, 0), ("reader", 12, 1)])?.residents;
    let mut cells = vec![0; 26];
    cells[13..].fill(4);
    if !connected {
        cells[13 + 6] = 0;
    }
    let scenario = relay::scenario(13, 2, cells, 4);
    let engine = RuleEngine::from_json(&scenario.to_string(), &Operators::default())?;
    Room::fresh("passage", engine, profile)
}

fn observations(connected: bool, commands: Vec<super::Command>) -> Result<Vec<Value>> {
    let mut room = experiment(connected)?;
    for command in commands {
        room.handle("walker", command)?;
    }
    let mut frames = Vec::new();
    for _ in 0..32 {
        assert!(room.step()?);
        let frame = view(&mut room, "reader");
        assert_eq!(frame["nearby"], json!([]));
        assert!(!frame.to_string().contains("walker"));
        frames.push(frame);
    }
    assert_eq!(inbox(&mut room, "reader")["messages"], json!([]));
    Ok(frames)
}

fn pulses(frames: &[Value]) -> Vec<i64> {
    frames
        .iter()
        .filter_map(|frame| {
            let end = frame["cells"]
                .as_array()
                .unwrap()
                .iter()
                .find(|cell| cell["x"] == 12 && cell["y"] == 1)
                .unwrap();
            (end["state"] == 9).then(|| frame["tick"].as_i64().unwrap())
        })
        .collect()
}

#[test]
fn passive_passage_requires_a_path_but_does_not_prove_origin() -> Result<()> {
    let enter = || action(1, 1, Action::Move { dx: 0, dy: 1 });
    let quiet = observations(true, vec![])?;
    assert!(pulses(&quiet).is_empty());
    assert_eq!(observations(false, vec![])?, quiet);
    assert_eq!(observations(false, vec![enter()])?, quiet);

    let passage = observations(true, vec![enter()])?;
    assert_eq!(pulses(&passage), [13]);
    // A direct operation precedes evolution, whereas entry is a rule in that phase.
    assert_eq!(observations(true, vec![operate(1, 2, 0)])?, passage);

    let leave = action(2, 16, Action::Move { dx: 0, dy: -1 });
    let return_to_wire = action(3, 17, Action::Move { dx: 0, dy: 1 });
    let twice = observations(true, vec![enter(), leave, return_to_wire])?;
    assert_eq!(pulses(&twice), [13, 29]);
    Ok(())
}

fn north() -> Action {
    Action::Move { dx: 0, dy: -1 }
}

fn build(room: &mut Room) -> Result<()> {
    // Two builders work from beside the wire. The other two approach its ends.
    for (name, steps) in [("aster", 2), ("birch", 2), ("coral", 8), ("dune", 8)] {
        for t in 1..=steps {
            room.handle(name, action(t, t as i64, north()))?;
        }
    }
    let place = |x| Action::Operate { code: 17, x, y: 7 };
    for x in 16..=23 {
        let t = 3 + 2 * (x - 16) as i64;
        if x != 16 {
            room.handle(
                "aster",
                action(t as u64 - 1, t - 1, Action::Move { dx: 1, dy: 0 }),
            )?;
        }
        room.handle("aster", action(t as u64, t, place(x)))?;
    }
    for t in 18..=21 {
        room.handle("aster", action(t, t as i64, Action::Move { dx: -1, dy: 0 }))?;
    }
    for t in [46, 58] {
        room.handle("aster", action(t, t as i64, place(19)))?;
    }
    room.handle(
        "birch",
        action(
            3,
            3,
            Action::Operate {
                code: 81,
                x: 24,
                y: 7,
            },
        ),
    )?;
    let south = || Action::Move { dx: 0, dy: 1 };
    for (t, cmd) in [
        (26, north()),
        (45, south()),
        (47, north()),
        (59, south()),
        (60, north()),
    ] {
        room.handle("dune", action(t, t as i64, cmd))?;
    }
    for t in [9, 34, 35, 43, 44, 56, 69] {
        room.handle(
            "coral",
            action(t, t as i64, if t == 43 { south() } else { north() }),
        )?;
    }
    Ok(())
}

#[tokio::test]
async fn four_residents_build_interrupt_and_restore_access_across_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let limits: Limits = serde_json::from_str(include_str!("../../examples/relay-limits.json"))?;
    let mut rt = Runtime::relay(dir.path(), "trial", 4).await?;
    assert!(rt.room.waiting());
    build(&mut rt.room)?;
    assert!(!rt.room.waiting());
    rt.commit(false).await?;
    let mut duration = 0;
    for tick in 1..=69 {
        if matches!(tick, 1 | 27 | 36 | 49) {
            let snapshot = rt.room.engine.world().snapshot();
            drop(rt);
            rt = Runtime::relay(dir.path(), "trial", 4).await?;
            rt.apply_limits(limits)?;
            assert_eq!(rt.room.engine.world().snapshot(), snapshot);
            assert!(!rt.room.waiting());
        }
        rt.advance().await?;
        assert_eq!(rt.room.state.tick, tick);
        let world = rt.room.engine.world();
        if matches!(tick, 26 | 47 | 60) {
            assert_eq!(world.cell(Position { x: 16, y: 7 }), Some(9));
        }
        let end = world.cell(Position { x: 24, y: 7 }).unwrap();
        match tick {
            3..=33 | 42..=67 => assert_eq!(end, 13),
            34 => {
                assert!((17..=20).contains(&end));
                duration = end - 13;
            }
            35..=41 => assert_eq!(end, 13 + duration.saturating_sub((tick - 34) as u8)),
            68 => assert_eq!(end, 13 + duration),
            _ => {}
        }
        if matches!(tick, 9 | 34 | 35 | 42 | 43 | 44 | 56 | 69) {
            let frame = view(&mut rt.room, "coral");
            let y = if matches!(tick, 35 | 42 | 69) { 7 } else { 8 };
            assert_eq!(frame["position"]["y"], y);
            assert!(!frame.to_string().contains("dune"));
        }
    }
    let receipts = inbox(&mut rt.room, "coral");
    let blocked: Vec<_> = receipts["plans"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|plan| plan["status"] == "unreachable")
        .map(|plan| plan["tick"].as_i64().unwrap())
        .collect();
    assert_eq!(blocked, [9, 34, 44, 56]);
    let past = rt.watch(Some(34)).await?;
    let frame = past["frames"].as_array().unwrap().last().unwrap();
    assert_eq!(frame["views"]["coral"]["position"]["y"], 8);
    assert_eq!(frame["cells"][7 * 41 + 24], 13 + duration);
    Ok(())
}

#[test]
fn simultaneous_entries_share_one_pulse_and_failed_steps_retry_cleanly() -> Result<()> {
    let mut room = experiment(true)?;
    // Use the empty row for the approach to keep the wire quiet.
    room.handle("reader", action(1, 1, north()))?;
    for t in 2..=13 {
        room.handle(
            "reader",
            action(t, t as i64, Action::Move { dx: -1, dy: 0 }),
        )?;
    }
    for _ in 0..13 {
        assert!(room.step()?);
    }
    for name in ["reader", "walker"] {
        room.handle(name, action(14, 14, Action::Move { dx: 0, dy: 1 }))?;
    }
    let snapshot = room.engine.world().snapshot();
    room.limits.max_writes = 1;
    assert!(!room.step()?);
    assert_eq!(room.engine.world().snapshot(), snapshot);
    room.limits = Limits::default();
    let mut hits = vec![];
    for tick in 14..=41 {
        assert!(room.step()?);
        if room.engine.world().cell(Position { x: 12, y: 1 }) == Some(9) {
            hits.push(tick);
        }
    }
    assert_eq!(hits, [26]);
    Ok(())
}

#[test]
fn movement_reads_terrain_before_simultaneous_edits() -> Result<()> {
    let mut profile = relay::profile(2)?;
    profile
        .residents
        .insert("aster".into(), Position { x: 0, y: 0 });
    profile
        .residents
        .insert("birch".into(), Position { x: 2, y: 0 });
    let source = relay::scenario(3, 1, vec![0, 13, 0], 4).to_string();
    let engine = RuleEngine::from_json(&source, &Operators::default())?;
    let mut room = Room::fresh("edit", engine, profile)?;
    let east = || Action::Move { dx: 1, dy: 0 };
    let change = |code| Action::Operate { code, x: 1, y: 0 };
    room.handle("aster", action(1, 1, east()))?;
    room.handle("birch", action(1, 1, change(81)))?;
    room.handle("birch", action(2, 2, change(17)))?;
    room.handle("birch", action(3, 3, change(81)))?;
    room.handle("aster", action(2, 3, east()))?;
    assert!(room.step()?);
    assert_eq!(view(&mut room, "aster")["position"]["x"], 0);
    assert!(room.step()?);
    assert!(room.step()?);
    assert_eq!(view(&mut room, "aster")["position"]["x"], 1);
    assert_eq!(room.engine.world().cell(Position { x: 1, y: 0 }), Some(13));
    Ok(())
}

#[test]
fn invalid_spawn_bindings_are_rejected_before_enrollment() -> Result<()> {
    let mut profile = relay::profile(1)?;
    profile
        .residents
        .insert("aster".into(), Position { x: 0, y: 0 });
    let mut source = relay::scenario(1, 1, vec![4], 4);
    let engine = RuleEngine::from_json(&source.to_string(), &Operators::default())?;
    profile.spawn_position = Some("missing".into());
    assert!(Room::fresh("missing", engine, profile.clone()).is_err());
    profile.spawn_position = Some("previous".into());
    source["schemas"][0]["fields"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"extra","kind":"bool"}));
    let engine = RuleEngine::from_json(&source.to_string(), &Operators::default())?;
    assert!(Room::fresh("wrong", engine, profile).is_err());
    Ok(())
}

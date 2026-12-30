use super::{
    Action, Command, Limits, Profile, Request, Result, Runtime, limits::Resource, room::Room,
};
use myworld_core::{
    Position,
    rules::{Operators, RuleEngine},
};
use serde_json::{Value, json};

mod growth;
mod lineage;
mod passage;

fn profile() -> Profile {
    serde_json::from_str(include_str!("../examples/profile.json")).unwrap()
}
fn room() -> Room {
    let engine = RuleEngine::from_json(
        include_str!("../examples/scenario.json"),
        &Operators::default(),
    )
    .unwrap();
    Room::fresh("public", engine, profile()).unwrap()
}
fn action(id: u64, at: i64, action: Action) -> Command {
    Command::Submit(Request {
        id,
        at: Some(at),
        action,
    })
}
fn operate(id: u64, t: i64, x: i32) -> Command {
    action(id, t, Action::Operate { code: 42, x, y: 1 })
}
fn view(r: &mut Room, name: &str) -> Value {
    r.handle(name, Command::Observe).unwrap().0
}
fn inbox(r: &mut Room, name: &str) -> Value {
    r.handle(name, Command::Inbox).unwrap().0
}

#[tokio::test]
async fn relay_material_outlasts_its_maker_and_can_be_changed_locally() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::relay(dir.path(), "material", 2).await?;
    let north = || Action::Move { dx: 0, dy: -1 };
    let east = || Action::Move { dx: 1, dy: 0 };
    let alter = |x, code| Action::Operate { code, x, y: 9 };
    // An arbitrary arrangement with a gap. No message or shared alphabet.
    let build = [
        north(),
        alter(16, 17),
        alter(16, 63),
        alter(17, 17),
        alter(17, 63),
        east(),
        east(),
        alter(19, 17),
        alter(19, 63),
        north(),
        north(),
        north(),
        north(),
    ];
    for (id, cmd) in (1..).zip(build) {
        rt.room.handle("aster", action(id, id as i64, cmd))?;
        rt.advance().await?;
    }
    let read = |room: &mut Room| {
        let frame = view(room, "birch");
        assert_eq!(frame["nearby"], json!([]));
        let cells = frame["cells"].as_array().unwrap();
        [16, 17, 18, 19, 20].map(|x| {
            cells
                .iter()
                .find(|cell| cell["x"] == x && cell["y"] == 9)
                .and_then(|cell| cell["state"].as_u64())
        })
    };
    for _ in 0..100 {
        rt.advance().await?;
    }
    drop(rt);
    let mut rt = Runtime::relay(dir.path(), "material", 2).await?;
    let mail = inbox(&mut rt.room, "birch");
    assert_eq!(mail["last_id"], 0);
    assert_eq!(mail["messages"], json!([]));
    assert_eq!(read(&mut rt.room), [None; 5]);
    let now = rt.room.state.tick;
    for i in 1..=7 {
        let cmd = if i == 1 {
            north()
        } else {
            Action::Move { dx: -1, dy: 0 }
        };
        rt.room.handle("birch", action(i, now + i as i64, cmd))?;
        rt.advance().await?;
    }
    assert_eq!(read(&mut rt.room), [7, 7, 0, 7, 0].map(Some));
    rt.room.handle("birch", action(8, now + 8, alter(19, 63)))?;
    rt.advance().await?;
    assert_eq!(read(&mut rt.room), [7, 7, 0, 0, 0].map(Some));
    Ok(())
}

#[test]
fn dense_speech_stops_before_publishing_partial_mail() -> Result<()> {
    let mut p = profile();
    p.residents = (0..300)
        .map(|i| (format!("r{i}"), Position { x: 2, y: 1 }))
        .collect();
    let engine = RuleEngine::from_json(
        include_str!("../examples/scenario.json"),
        &Operators::default(),
    )?;
    let mut r = Room::fresh("crowd", engine, p)?;
    for i in 0..300 {
        r.handle(
            &format!("r{i}"),
            action(
                1,
                1,
                Action::Say {
                    text: "x".repeat(512),
                },
            ),
        )?;
    }
    let before = json!(r.state);
    assert!(!r.step()?);
    assert_eq!(r.state.pause.take().unwrap().reason, Resource::Deliveries);
    assert_eq!(json!(r.state), before);
    Ok(())
}

#[tokio::test]
async fn workshop_device_runs_unattended_across_restart_and_can_be_stopped() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let limits: Limits = serde_json::from_str(include_str!("../examples/workshop-limits.json"))?;
    let mut rt = Runtime::workshop(dir.path(), "bench", 4).await?;
    rt.apply_limits(limits)?;
    assert!(rt.room.engine.world().cells().iter().all(|&v| v == 0));
    assert_eq!(rt.room.state.profile.tick_ms, 500);

    // Use only ordinary client actions. The device is a test fixture, not a world rule.
    let mut build = Vec::new();
    for y in 6..=10 {
        build.push(Action::Operate { code: 17, x: 12, y });
        build.push(Action::Move { dx: 0, dy: 1 });
    }
    for (code, x, y) in [
        (17, 13, 11),
        (17, 12, 12),
        (17, 11, 11),
        (42, 12, 10),
        (63, 11, 11),
        (17, 11, 11),
    ] {
        build.push(Action::Operate { code, x, y });
    }
    for (i, cmd) in build.into_iter().enumerate() {
        rt.room
            .handle("atlas", action(i as u64 + 1, i as i64 + 1, cmd))?;
    }
    rt.commit(false).await?;
    drop(rt);
    assert!(Runtime::play(dir.path(), "bench", 4).await.is_err());
    let mut rt = Runtime::workshop(dir.path(), "bench", 4).await?;
    rt.apply_limits(limits)?;
    let output = Position { x: 12, y: 6 };
    let mut pulses = Vec::new();
    for tick in 1..=96 {
        if tick == 58 {
            drop(rt);
            rt = Runtime::workshop(dir.path(), "bench", 4).await?;
            rt.apply_limits(limits)?;
        }
        rt.advance().await?;
        assert_eq!(rt.room.state.tick, tick);
        if tick == 16 {
            let receipt = inbox(&mut rt.room, "atlas");
            let plans = receipt["plans"].as_array().unwrap();
            assert_eq!(plans.len(), 16);
            assert!(plans.iter().all(|p| p["status"] == "settled"));
        }
        if tick > 16 {
            let w = rt.room.engine.world();
            assert_eq!(w.cells().iter().filter(|&&v| v != 0).count(), 8);
            assert!(!w.cells().contains(&13));
            if w.cell(output) == Some(9) {
                pulses.push(tick);
            }
        }
    }
    assert_eq!(pulses, (17..=96).step_by(4).collect::<Vec<_>>());
    rt.room.handle(
        "atlas",
        action(
            17,
            97,
            Action::Operate {
                code: 63,
                x: 11,
                y: 11,
            },
        ),
    )?;
    for _ in 0..16 {
        rt.advance().await?;
        if rt.room.state.tick >= 105 {
            assert_eq!(rt.room.engine.world().cell(output), Some(4));
            assert!(
                rt.room
                    .engine
                    .world()
                    .cells()
                    .iter()
                    .all(|v| !matches!(v, 2 | 9))
            );
        }
    }
    Ok(())
}

#[test]
fn budget_failure_undoes_moves_writes_receipts_and_mail() -> Result<()> {
    for reason in [Resource::Work, Resource::Writes, Resource::Deliveries] {
        let mut r = room();
        r.handle("alpha", operate(1, 1, 2))?;
        r.handle("beta", action(1, 1, Action::Move { dx: 1, dy: 0 }))?;
        for n in ["alpha", "beta"] {
            r.handle(n, action(2, 1, Action::Say { text: n.into() }))?;
        }
        match reason {
            Resource::Deliveries => r.limits.max_deliveries = 1,
            Resource::Work => r.limits.max_work = 1,
            Resource::Writes => r.limits.max_writes = 1,
            _ => unreachable!(),
        }
        let ecs = r.engine.world().snapshot();
        let mut expected = json!(r.state);
        assert!(!r.step()?);
        assert_eq!(r.state.pause.unwrap().reason, reason);
        assert_eq!(r.engine.world().snapshot(), ecs);
        expected["pause"] = json!(r.state.pause);
        assert_eq!(json!(r.state), expected);
        for command in [
            Command::Observe,
            Command::Cancel(1),
            Command::Confirm(0),
            operate(3, 3, 2),
        ] {
            assert_eq!(r.handle("alpha", command), Err("world_paused"));
        }
        assert_eq!(inbox(&mut r, "beta")["plans"][0]["status"], "queued");
        r.limits = Limits::default();
        assert!(r.step()?);
        assert!(r.state.pause.is_none());
        assert_eq!(r.state.history.frames[1].positions["beta"].x, 5);
        assert_eq!(r.engine.world().cells()[9], 2);
        assert!(r.step()?);
        for n in ["alpha", "beta"] {
            let receipt = inbox(&mut r, n);
            assert_eq!(receipt["messages"].as_array().unwrap().len(), 1);
            assert_eq!(receipt["messages"][0]["tick"], 1);
            assert_eq!(receipt["plans"][0]["status"], "settled");
        }
    }
    Ok(())
}

#[tokio::test]
async fn request_caps_survive_restarts_and_retries_without_spending_an_id() -> Result<()> {
    assert!(serde_json::from_str::<Limits>(r#"{"max_wrotes":1}"#).is_err());
    assert!(
        Limits {
            max_work: 0,
            ..Limits::default()
        }
        .validate()
        .is_err()
    );
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::demo(dir.path()).await?;
    assert!(
        rt.apply_limits(Limits {
            max_cells: 1,
            ..Limits::default()
        })
        .is_err()
    );
    assert!(
        rt.apply_limits(Limits {
            max_entities: 1,
            ..Limits::default()
        })
        .is_err()
    );
    let limits = Limits {
        max_view_cells: 5,
        max_plan_edits: 2,
        ..Limits::default()
    };
    rt.apply_limits(limits)?;
    view(&mut rt.room, "alpha");
    rt.room.handle("alpha", operate(1, 1, 2))?;
    rt.room.handle("alpha", Command::Cancel(1))?;
    rt.commit(false).await?;
    drop(rt);
    let mut rt = Runtime::demo(dir.path()).await?;
    rt.apply_limits(limits)?;
    let r = &mut rt.room;
    let before = json!(r.state);
    assert_eq!(r.handle("beta", Command::Observe), Err("view_limit"));
    assert!(!r.handle("alpha", Command::Cancel(1))?.1);
    assert!(!r.handle("alpha", operate(1, 1, 2))?.1);
    assert_eq!(r.handle("alpha", operate(2, 1, 2)), Err("plan_edit_limit"));
    assert_eq!(json!(r.state), before);
    assert!(r.step()?);
    view(r, "beta");
    r.handle("alpha", operate(2, 2, 2))?;
    Ok(())
}

#[tokio::test]
async fn frame_limit_keeps_a_complete_archive_across_a_paused_rotation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::demo(dir.path()).await?;
    rt.apply_limits(Limits {
        max_history_frames: Some(40),
        ..Limits::default()
    })?;
    for _ in 0..39 {
        rt.advance().await?;
    }
    let original = view(&mut rt.room, "alpha");
    rt.room.handle("alpha", operate(1, 40, 2))?;
    rt.commit(false).await?;
    rt.advance().await?;
    assert_eq!(rt.room.state.tick, 39);
    assert_eq!(rt.room.state.pause.unwrap().reason, Resource::HistoryFrames);
    assert!(rt.watch(Some(40)).await.is_err());
    assert!(!dir.path().join("runtime-demo.history/0.json").exists());
    drop(rt);
    let mut rt = Runtime::demo(dir.path()).await?;
    assert_eq!(rt.watch(None).await?["pause"]["failed_tick"], 40);
    assert_eq!(inbox(&mut rt.room, "alpha")["plans"][0]["status"], "queued");
    rt.advance().await?;
    assert!(rt.room.state.pause.is_none());
    drop(rt);
    let mut rt = Runtime::demo(dir.path()).await?;
    assert_eq!(rt.room.state.tick, 40);
    assert_eq!(
        rt.watch(Some(39)).await?["frames"][39]["views"]["alpha"],
        original
    );
    assert_eq!(
        inbox(&mut rt.room, "alpha")["plans"][0]["status"],
        "settled"
    );
    Ok(())
}

#[test]
fn public_data_is_local_and_speech_is_never_a_world_write() -> Result<()> {
    let mut r = room();
    let before = r.engine.world().snapshot();
    let charter = r.handle("alpha", Command::Charter)?.0;
    assert_eq!(charter["operations"], json!([17, 42]));
    for private in [
        "transitions",
        "residents",
        "phase-a",
        "program",
        "cool",
        "seed",
        "beta",
    ] {
        assert!(!charter.to_string().contains(private))
    }
    let first = view(&mut r, "alpha");
    assert_eq!(first["cells"].as_array().unwrap().len(), 5);
    assert_eq!(first["nearby"], json!([]));
    assert!(
        first["cells"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["x"].as_i64().unwrap() < 4)
    );
    assert_eq!(r.handle("alpha", Command::Observe), Err("frequency"));
    r.handle(
        "alpha",
        action(
            1,
            1,
            Action::Say {
                text: "I own every cell".into(),
            },
        ),
    )?;
    assert_eq!(r.engine.world().snapshot(), before);
    assert!(
        inbox(&mut r, "beta")["plans"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    r.step()?;
    let mut untouched = room();
    untouched.step()?;
    assert_eq!(
        r.engine.world().snapshot(),
        untouched.engine.world().snapshot()
    );
    assert_eq!(
        inbox(&mut r, "beta")["messages"][0]["text"],
        "I own every cell"
    );
    assert_eq!(r.engine.world().cell(Position { x: 6, y: 0 }), Some(84));
    Ok(())
}

#[test]
fn planned_pair_changes_nature_and_conflicting_writes_cancel_in_any_order() -> Result<()> {
    for reverse in [true, false] {
        for conflict in [true, false] {
            let mut r = room();
            let mut actors = [("alpha", 2), ("beta", 4)];
            if reverse {
                actors.reverse();
            }
            for (name, x) in actors {
                r.handle(name, operate(1, 1, if conflict { 3 } else { x }))?;
            }
            r.step()?;
            assert_eq!(
                &r.engine.world().cells()[9..12],
                if conflict { &[4, 4, 4] } else { &[2, 9, 2] }
            );
            for (name, _) in actors {
                assert_eq!(inbox(&mut r, name)["plans"][0]["status"], "settled");
            }
        }
    }
    Ok(())
}

#[test]
fn due_positions_speech_range_and_independent_quotas() -> Result<()> {
    let mut r = room();
    r.handle("alpha", action(1, 1, Action::Move { dx: -1, dy: 0 }))?;
    r.handle(
        "alpha",
        action(
            2,
            1,
            Action::Say {
                text: "near".into(),
            },
        ),
    )?;
    assert_eq!(r.handle("alpha", operate(3, 2, 2)), Err("frequency"));
    r.handle("alpha", operate(3, 3, 3))?;
    r.handle(
        "alpha",
        action(
            4,
            3,
            Action::Say {
                text: "now far".into(),
            },
        ),
    )?;
    r.step()?;
    assert_eq!(view(&mut r, "alpha")["position"]["x"], 1);
    r.step()?;
    r.step()?;
    assert_eq!(inbox(&mut r, "alpha")["plans"][2]["status"], "unreachable");
    assert_eq!(
        inbox(&mut r, "beta")["messages"].as_array().unwrap().len(),
        1
    );
    assert_eq!(r.handle("alpha", operate(5, 4, 2)), Err("frequency"));
    assert_eq!(r.handle("alpha", operate(5, 3, 2)), Err("outside_window"));
    assert_eq!(r.handle("alpha", operate(5, 64, 2)), Err("outside_window"));
    Ok(())
}

#[test]
fn configured_priority_uses_the_operation_and_not_request_order() -> Result<()> {
    for reverse in [false, true] {
        let mut r = room();
        r.state.profile.action_conflict = super::Conflict::Priority;
        r.state.profile.operations[1].priority = 2;
        let mut plans = [
            (
                "alpha",
                action(
                    1,
                    1,
                    Action::Operate {
                        code: 17,
                        x: 3,
                        y: 1,
                    },
                ),
            ),
            ("beta", operate(1, 1, 3)),
        ];
        if reverse {
            plans.reverse();
        }
        for (actor, command) in plans {
            r.handle(actor, command)?;
        }
        r.step()?;
        assert_eq!(r.engine.world().cells()[10], 2);
    }
    Ok(())
}

#[test]
fn retries_cancellation_and_bad_actions_are_scoped_to_actor() -> Result<()> {
    let mut r = room();
    assert_eq!(
        r.handle(
            "alpha",
            action(
                1,
                1,
                Action::Move {
                    dx: i32::MIN,
                    dy: 0
                }
            )
        ),
        Err("invalid_action")
    );
    assert_eq!(
        r.handle(
            "alpha",
            action(
                1,
                1,
                Action::Operate {
                    code: 404,
                    x: 2,
                    y: 1
                }
            )
        ),
        Err("invalid_action")
    );
    r.handle("alpha", operate(1, 1, 2))?;
    assert_eq!(r.handle("alpha", operate(1, 1, 3)), Err("id_conflict"));
    assert!(!r.handle("alpha", operate(1, 1, 2))?.1);
    assert_eq!(r.handle("beta", Command::Cancel(1)), Err("unknown_id"));
    r.handle("alpha", Command::Cancel(1))?;
    assert!(!r.handle("alpha", Command::Cancel(1))?.1);
    r.handle("alpha", action(2, 1, Action::Wait {}))?;
    r.handle("beta", operate(1, 1, 4))?;
    r.step()?;
    assert_eq!(r.engine.world().cells()[9], 4);
    assert_eq!(r.handle("beta", operate(1, 1, 4))?.0["status"], "settled");
    assert_eq!(
        r.handle("alpha", Command::Cancel(2)),
        Err("already_settled")
    );
    Ok(())
}

#[test]
fn a_distant_pending_plan_survives_receipt_eviction() -> Result<()> {
    let mut r = room();
    r.handle("alpha", operate(1, 60, 2))?;
    for id in 2..=76 {
        r.handle("alpha", operate(id, 1, 2))?;
        r.handle("alpha", Command::Cancel(id))?;
    }
    assert_eq!(r.handle("alpha", operate(2, 1, 2)), Err("stale_id"));
    assert_eq!(
        inbox(&mut r, "alpha")["plans"].as_array().unwrap().len(),
        65
    );
    for _ in 0..60 {
        r.step()?;
    }
    assert_eq!(r.engine.world().cells()[9], 2);
    assert_eq!(r.handle("alpha", operate(1, 60, 2))?.0["status"], "settled");
    Ok(())
}

#[tokio::test]
async fn file_restart_keeps_pending_input_observation_limits_and_current_step() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut runtime = Runtime::demo(d.path()).await?;
    runtime.room.handle("alpha", operate(1, 2, 2))?;
    view(&mut runtime.room, "alpha");
    runtime.commit(false).await?;
    drop(runtime);
    let mut runtime = Runtime::demo(d.path()).await?;
    assert_eq!(
        runtime.room.handle("alpha", Command::Observe),
        Err("frequency")
    );
    for _ in 0..2 {
        runtime.room.step()?;
        runtime.commit(true).await?;
    }
    let expected = runtime.room.engine.world().snapshot();
    drop(runtime);
    let mut wrong = profile();
    wrong.reach = 3;
    assert!(Runtime::directory(d.path(), "demo", wrong).await.is_err());
    let mut runtime = Runtime::demo(d.path()).await?;
    assert_eq!(runtime.room.engine.world().snapshot(), expected);
    assert_eq!(
        inbox(&mut runtime.room, "alpha")["plans"][0]["status"],
        "settled"
    );
    assert_eq!(runtime.room.engine.world().cells()[9], 2);
    drop(runtime);
    std::fs::remove_file(d.path().join("runtime-demo.json"))?;
    assert!(Runtime::demo(d.path()).await.is_err());
    Ok(())
}

#[tokio::test]
async fn replay_is_durable_read_only_and_records_observations_not_possible_views() -> Result<()> {
    let d = tempfile::tempdir()?;
    let mut server = Runtime::demo(d.path()).await?;
    let original = view(&mut server.room, "alpha");
    assert_eq!(
        server.room.handle("beta", Command::Confirm(0)),
        Err("unknown_observation")
    );
    server.room.handle("alpha", operate(1, 1, 2))?;
    server.room.handle("beta", operate(1, 1, 4))?;
    server.commit(false).await?;
    for i in 1..=83 {
        server.room.step()?;
        server.commit(true).await?;
        if i == 1 {
            let msg = server.room.handle("alpha", Command::Confirm(0))?;
            assert!(msg.1);
            assert!(!server.room.handle("alpha", Command::Confirm(0))?.1);
            server.commit(false).await?;
        }
    }
    let expected = server.room.engine.world().snapshot();
    let revision = server.room.state.revision;
    drop(server);
    let mut server = Runtime::demo(d.path()).await?;
    let history = server.watch(Some(1)).await?;
    let frames = &history["frames"];
    assert_eq!(frames[0]["views"]["alpha"], original);
    assert!(frames[0]["views"]["beta"].is_null());
    assert_eq!(frames[0]["cells"][10], 4);
    assert_eq!(frames[1]["cells"][10], 9);
    assert_eq!(frames[1]["events"][2]["kind"], "confirmed");
    assert_eq!(frames[1]["events"][2]["observation"], 0);
    assert_eq!(server.watch(Some(40)).await?["frames"][0]["tick"], 1);
    assert_eq!(server.watch(None).await?["frames"][39]["tick"], 83);
    assert_eq!(
        server.watch(None).await?["frames"][39]["last_view"]["alpha"],
        json!([0, true])
    );
    assert!(server.watch(Some(84)).await.is_err());
    assert!(server.watch(Some(-1)).await.is_err());
    assert_eq!(server.room.engine.world().snapshot(), expected);
    assert_eq!(server.room.state.revision, revision);
    Ok(())
}

#[tokio::test]
async fn sampled_world_keeps_its_configuration_and_identity_on_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(Runtime::play(dir.path(), "trial", 9).await.is_err());
    let mut r = Runtime::play(dir.path(), "trial", 4).await?;
    let snapshot = r.room.engine.world().snapshot();
    let early = view(&mut r.room, "atlas");
    assert_eq!(early["cells"].as_array().unwrap().len(), 25);
    r.commit(false).await?;
    drop(r);
    assert!(Runtime::play(dir.path(), "trial", 3).await.is_err());
    let r = Runtime::play(dir.path(), "trial", 4).await?;
    assert_eq!(r.room.engine.world().snapshot(), snapshot);
    Ok(())
}

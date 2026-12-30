use super::{Action, Command, Profile, Request, Result, Runtime, room::Room};
use myworld_core::{
    Position,
    rules::{Operators, RuleEngine},
};
use serde_json::{Value, json};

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

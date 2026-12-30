use super::{Action, Command, Limits, Position, Result, Runtime, action, inbox, view};
use serde_json::json;

fn at(rt: &Runtime, x: i32, y: i32) -> u8 {
    rt.room.engine.world().cell(Position { x, y }).unwrap()
}

fn op(code: u32, x: i32, y: i32) -> Action {
    Action::Operate { code, x, y }
}

async fn act(rt: &mut Runtime, name: &str, cmd: Action) -> Result<()> {
    let t = rt.room.state.tick + 1;
    rt.room.handle(name, action(t as u64, t, cmd))?;
    rt.advance().await?;
    assert_eq!(rt.room.state.tick, t);
    Ok(())
}

#[tokio::test]
async fn a_pulse_crosses_generations_and_a_later_group_can_change_the_result() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::lineage(dir.path(), "field", 4).await?;
    let limits: Limits = serde_json::from_str(include_str!("../../examples/lineage-limits.json"))?;
    rt.apply_limits(limits)?;
    let count = rt.room.engine.world().entities().count();
    assert_eq!(rt.room.check_handoff(2), Err("generation_unused"));
    let south = || Action::Move { dx: 0, dy: 1 };
    let north = || Action::Move { dx: 0, dy: -1 };
    let first = "g1-iris";
    act(&mut rt, first, op(55, 36, 23)).await?;
    act(&mut rt, first, south()).await?;
    assert_eq!(at(&rt, 36, 23), 23);
    assert_eq!(at(&rt, 36, 24), 30);
    act(&mut rt, first, north()).await?;
    act(&mut rt, first, Action::Move { dx: -1, dy: 0 }).await?;
    assert_eq!(at(&rt, 35, 22), 9);
    act(
        &mut rt,
        "g1-jade",
        Action::Say {
            text: "first group".into(),
        },
    )
    .await?;
    assert_eq!(
        inbox(&mut rt.room, first)["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(at(&rt, 36, 23), 24);
    view(&mut rt.room, first);
    let previous: Vec<_> = rt.room.engine.world().positions().collect();
    assert!(rt.handoff(2).await?);
    assert_eq!(at(&rt, 36, 24), 31);
    assert_eq!(at(&rt, 36, 23), 25);
    assert_eq!(rt.room.engine.world().entities().count(), count);
    assert!(
        previous
            .iter()
            .all(|(id, _)| rt.room.engine.world().position(*id).is_none())
    );
    assert_eq!(rt.room.handle(first, Command::Observe), Err("unauthorized"));
    let second = "g2-iris";
    assert_eq!(
        inbox(&mut rt.room, second),
        json!({"tick":6,"plans":[],"last_id":0,"messages":[]})
    );
    act(&mut rt, second, south()).await?;
    act(&mut rt, second, south()).await?;
    assert_eq!(
        inbox(&mut rt.room, second)["plans"][1]["status"],
        "unreachable"
    );
    act(&mut rt, second, op(42, 36, 23)).await?;
    assert_eq!(at(&rt, 36, 24), 30);
    act(&mut rt, second, south()).await?;
    assert_eq!(view(&mut rt.room, second)["position"]["y"], 24);
    act(&mut rt, second, op(17, 36, 25)).await?;
    act(&mut rt, second, op(63, 36, 25)).await?;
    while rt.room.state.tick < 39 {
        rt.advance().await?;
    }
    view(&mut rt.room, second);
    assert!(rt.handoff(3).await?);
    assert_eq!(rt.room.state.tick, 40);
    drop(rt);
    let mut rt = Runtime::lineage(dir.path(), "field", 4).await?;
    assert_eq!(rt.room.state.generation, Some(3));
    assert_eq!(rt.room.engine.world().entities().count(), count);
    let v = view(&mut rt.room, "g3-iris");
    assert!(
        v["cells"]
            .as_array()
            .unwrap()
            .contains(&json!({"x":36,"y":25,"state":7}))
    );
    assert_eq!(v["nearby"], json!([]));
    for (tick, generation) in [(5, 1), (6, 2), (39, 2), (40, 3)] {
        let history = rt.watch(Some(tick)).await?;
        let f = history["frames"].as_array().unwrap().last().unwrap();
        assert_eq!(f["generation"], generation);
        let name = format!("g{generation}-iris");
        assert!(f["positions"].get(&name).is_some());
        if tick == 6 || tick == 40 {
            assert_eq!(f["events"][0]["kind"], "generation");
            assert_eq!(
                f["last_view"].get(format!("g{}-iris", generation - 1)),
                None
            );
        } else {
            assert_eq!(f["views"][&name]["tick"], tick);
        }
    }
    Ok(())
}

#[tokio::test]
async fn pending_plans_and_budget_pause_do_not_retire_anyone() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::lineage(dir.path(), "pending", 4).await?;
    let who = "g1-kite";
    rt.room.handle(who, action(1, 7, Action::Wait {}))?;
    assert_eq!(rt.room.check_handoff(2), Err("pending_plans"));
    assert!(rt.handoff(2).await.is_err());
    assert_eq!(rt.room.state.tick, 0);
    rt.room.handle(who, Command::Cancel(1))?;
    assert_eq!(rt.room.check_handoff(3), Err("wrong_generation"));
    rt.room.limits.max_history_frames = Some(1);
    assert!(!rt.handoff(2).await?);
    drop(rt);
    let mut rt = Runtime::lineage(dir.path(), "pending", 4).await?;
    assert_eq!(rt.room.state.generation, Some(1));
    assert_eq!(rt.room.check_handoff(2), Err("world_paused"));
    assert_eq!(inbox(&mut rt.room, who)["plans"][0]["status"], "cancelled");
    rt.advance().await?;
    assert!(rt.handoff(2).await?);
    assert_eq!(rt.room.check_handoff(2), Err("wrong_generation"));
    Ok(())
}

#[tokio::test]
async fn full_grid_material_stress_stays_within_the_lineage_budget() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::lineage(dir.path(), "budget", 8).await?;
    rt.apply_limits(serde_json::from_str(include_str!(
        "../../examples/lineage-limits.json"
    ))?)?;
    let (width, height) = rt.room.engine.world().dimensions();
    assert_eq!((width, height), (81, 51));
    // Synthetic dense inputs exercise neighbor counts and a write at every cell.
    let reference = rt.room.engine.world().entities().count();
    for (initial, after) in [(23, 23), (30, 30), (24, 25), (25, 23), (9, 2), (2, 4)] {
        for x in 0..width {
            for y in 0..height {
                rt.room.engine.set_cell(Position { x, y }, initial)?;
            }
        }
        assert!(rt.room.step()?);
        assert!(rt.room.engine.world().cells().iter().all(|s| *s == after));
        assert_eq!(rt.room.engine.world().entities().count(), reference);
    }
    Ok(())
}

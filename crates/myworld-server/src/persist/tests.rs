use super::{CREATE_RUNTIME, Runtime};
use crate::{Action, Command, Request, Result};
use myworld_genesis::{CREATE_GENESIS, Store};
use myworld_postgres::{CREATE_TABLE, load};
use sqlx::{Connection, PgConnection};

async fn isolated_store(id: &str) -> Result<Store> {
    let mut conn = PgConnection::connect(&std::env::var("MYWORLD_TEST_DATABASE_URL")?).await?;
    sqlx::query("SET search_path TO pg_temp")
        .execute(&mut conn)
        .await?;
    for ddl in [
        CREATE_TABLE,
        CREATE_GENESIS,
        CREATE_RUNTIME,
        super::CREATE_HISTORY,
    ] {
        sqlx::query(&ddl.replacen("CREATE TABLE", "CREATE TEMP TABLE", 1))
            .execute(&mut conn)
            .await?;
    }
    Store::postgres(conn, id).await
}

#[tokio::test]
#[ignore = "requires MYWORLD_TEST_DATABASE_URL for an isolated test database"]
async fn postgres_restores_new_material_before_its_next_pulse() -> Result<()> {
    let mut store = isolated_store("growth").await?;
    myworld_genesis::start(&mut store, crate::growth::sample).await?;
    let profile = crate::growth::profile(4)?;
    let mut rt = Runtime::open(store, None, profile.clone(), false).await?;
    rt.room.handle(
        "g1-ash",
        Command::Submit(Request {
            id: 1,
            at: None,
            action: Action::Operate {
                code: 42,
                x: 37,
                y: 24,
            },
        }),
    )?;
    let index = 23 * 85 + 37;
    let output = 22 * 85 + 38;
    assert_eq!(rt.room.engine.world().cells()[index], 0);
    rt.advance().await?;
    let snapshot = rt.room.engine.world().snapshot();
    let mut rt = Runtime::open(rt.store, None, profile, false).await?;
    assert_eq!(rt.room.engine.world().snapshot(), snapshot);
    assert_eq!(rt.room.engine.world().cells()[index], 24);
    rt.advance().await?;
    assert_eq!(rt.room.engine.world().cells()[output], 24);
    rt.advance().await?;
    assert_eq!(rt.room.engine.world().cells()[output], 0);
    let frames = rt.watch(None).await?;
    assert_eq!(frames["frames"][1]["cells"][index], 24);
    assert_eq!(frames["frames"][2]["cells"][output], 24);
    Ok(())
}

#[tokio::test]
#[ignore = "requires MYWORLD_TEST_DATABASE_URL for an isolated test database"]
async fn postgres_handoff_commits_the_grid_roster_and_history_together() -> Result<()> {
    let mut store = isolated_store("lineage").await?;
    myworld_genesis::start(&mut store, crate::lineage::sample).await?;
    let profile = crate::lineage::profile(4)?;
    let mut rt = Runtime::open(store, None, profile.clone(), false).await?;
    rt.room.handle(
        "g1-iris",
        Command::Submit(Request {
            id: 1,
            at: None,
            action: Action::Operate {
                code: 55,
                x: 36,
                y: 23,
            },
        }),
    )?;
    rt.advance().await?;
    let before = rt.room.engine.world().snapshot();
    sqlx::query("ALTER TABLE myworld_runtime ADD CONSTRAINT hold CHECK(tick<2)")
        .execute(rt.store.postgres_connection().unwrap())
        .await?;
    assert!(rt.handoff(2).await.is_err());
    let mut rt = Runtime::open(rt.store, None, profile.clone(), false).await?;
    assert_eq!(rt.room.engine.world().snapshot(), before);
    assert_eq!(rt.room.state.generation, Some(1));
    assert!(rt.watch(Some(2)).await.is_err());
    sqlx::query("ALTER TABLE myworld_runtime DROP CONSTRAINT hold")
        .execute(rt.store.postgres_connection().unwrap())
        .await?;
    assert!(rt.handoff(2).await?);
    let mut rt = Runtime::open(rt.store, None, profile, false).await?;
    assert_eq!(rt.room.state.generation, Some(2));
    assert_eq!(
        rt.room
            .engine
            .world()
            .cell(myworld_core::Position { x: 36, y: 23 }),
        Some(23)
    );
    assert_eq!(
        rt.room.handle("g1-iris", Command::Inbox),
        Err("unauthorized")
    );
    assert_eq!(rt.room.handle("g2-iris", Command::Inbox)?.0["last_id"], 0);
    let history = rt.watch(None).await?;
    assert_eq!(history["frames"][1]["generation"], 1);
    assert_eq!(history["frames"][2]["events"][0]["generation"], 2);
    Ok(())
}

#[tokio::test]
#[ignore = "requires MYWORLD_TEST_DATABASE_URL for an isolated test database"]
async fn relay_enrollment_and_position_memory_survive_postgres_restarts() -> Result<()> {
    let mut store = isolated_store("relay").await?;
    myworld_genesis::start(&mut store, crate::relay::sample).await?;
    let profile = crate::relay::profile(4)?;
    let mut runtime = Runtime::open(store, None, profile.clone(), false).await?;
    assert!(runtime.room.waiting());
    runtime.room.handle(
        "aster",
        Command::Submit(Request {
            id: 1,
            at: None,
            action: Action::Move { dx: -1, dy: 0 },
        }),
    )?;
    runtime.commit(false).await?;
    let mut runtime = Runtime::open(runtime.store, None, profile.clone(), false).await?;
    assert!(!runtime.room.waiting());
    let pos = myworld_core::Position { x: 15, y: 10 };
    for state in [9, 2, 4, 4] {
        runtime.advance().await?;
        assert_eq!(runtime.room.engine.world().cell(pos), Some(state));
        let snapshot = runtime.room.engine.world().snapshot();
        runtime = Runtime::open(runtime.store, None, profile.clone(), false).await?;
        assert_eq!(runtime.room.engine.world().snapshot(), snapshot);
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires MYWORLD_TEST_DATABASE_URL for an isolated test database"]
async fn atomic_runtime_commit_restart_and_failed_step() -> Result<()> {
    let id = "runtime";
    let profile = || serde_json::from_str(include_str!("../../examples/profile.json")).unwrap();
    let store = isolated_store(id).await?;
    let mut runtime = Runtime::open(store, None, profile(), true).await?;
    let request = || {
        Command::Submit(Request {
            id: 1,
            at: Some(1),
            action: Action::Operate {
                code: 42,
                x: 2,
                y: 1,
            },
        })
    };
    runtime.room.handle("alpha", request())?;
    runtime.commit(false).await?;
    let mut runtime = Runtime::open(runtime.store, None, profile(), false).await?;
    assert_eq!(
        runtime.room.handle("alpha", request())?.0["status"],
        "queued"
    );
    runtime.room.limits.max_work = 1;
    runtime.advance().await?;
    assert_eq!(runtime.room.state.tick, 0);
    assert_eq!(runtime.watch(None).await?["pause"]["reason"], "work");
    assert_eq!(runtime.room.engine.world().cells()[9], 4);
    let mut runtime = Runtime::open(runtime.store, None, profile(), false).await?;
    assert_eq!(runtime.watch(None).await?["pause"]["failed_tick"], 1);
    assert_eq!(
        runtime.room.handle("alpha", Command::Inbox)?.0["plans"][0]["status"],
        "queued"
    );
    runtime.advance().await?;
    assert!(runtime.room.state.pause.is_none());
    assert_eq!(
        runtime.room.handle("alpha", request())?.0["status"],
        "settled"
    );
    let saved = runtime.room.engine.world().snapshot();
    assert_eq!(saved.cells[9], 2);
    let mut runtime = Runtime::open(runtime.store, None, profile(), false).await?;
    assert_eq!(
        runtime.room.handle("alpha", request())?.0["status"],
        "settled"
    );
    assert_eq!(runtime.room.engine.world().snapshot(), saved);
    sqlx::query("ALTER TABLE myworld_runtime ADD CONSTRAINT pause CHECK(tick<2)")
        .execute(runtime.store.postgres_connection().unwrap())
        .await?;
    runtime.room.step()?;
    assert!(runtime.commit(true).await.is_err());
    let latest = load(runtime.store.postgres_connection().unwrap(), id, i64::MAX)
        .await?
        .unwrap();
    assert_eq!(latest.snapshot(), saved);
    let mut reopened = Runtime::open(runtime.store, None, profile(), false).await?;
    assert_eq!(reopened.room.engine.world().snapshot(), saved);
    sqlx::query("ALTER TABLE myworld_runtime DROP CONSTRAINT pause")
        .execute(reopened.store.postgres_connection().unwrap())
        .await?;
    while reopened.room.state.tick < 39 {
        reopened.room.step()?;
        reopened.commit(true).await?;
    }
    sqlx::query("ALTER TABLE myworld_runtime ADD CONSTRAINT pause CHECK(tick<40)")
        .execute(reopened.store.postgres_connection().unwrap())
        .await?;
    reopened.room.step()?;
    assert!(reopened.commit(true).await.is_err());
    let mut server = Runtime::open(reopened.store, None, profile(), false).await?;
    assert_eq!(server.room.state.tick, 39);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM myworld_history")
        .fetch_one(server.store.postgres_connection().unwrap())
        .await?;
    assert_eq!(count, 0);
    sqlx::query("ALTER TABLE myworld_runtime DROP CONSTRAINT pause")
        .execute(server.store.postgres_connection().unwrap())
        .await?;
    server.room.step()?;
    server.commit(true).await?;
    assert_eq!(server.watch(Some(1)).await?["frames"][1]["cells"][9], 2);
    Ok(())
}

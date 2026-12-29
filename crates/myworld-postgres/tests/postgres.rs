use myworld_core::{Field, Kind, Position, Record, Schema, Value, World};
use myworld_postgres::{CREATE_TABLE, Error, load, save};
use sqlx::{Connection, PgConnection, postgres::PgConnectOptions};
use std::error::Error as StdError;

#[test]
#[ignore = "requires an explicit MYWORLD_TEST_DATABASE_URL pointing at an isolated test database"]
fn checkpoint_roundtrip() -> Result<(), Box<dyn StdError>> {
    let options: PgConnectOptions = std::env::var("MYWORLD_TEST_DATABASE_URL")?.parse()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run(options))
}

async fn run(options: PgConnectOptions) -> Result<(), Box<dyn StdError>> {
    let mut conn = PgConnection::connect_with(&options).await?;
    // No permanent schema changes, and never fall through to an existing table.
    sqlx::query("SET search_path TO pg_temp")
        .execute(&mut conn)
        .await?;
    let ddl = CREATE_TABLE.replacen("CREATE TABLE", "CREATE TEMP TABLE", 1);
    sqlx::query(&ddl).execute(&mut conn).await?;

    let mut world = World::new(3, 1, vec![0, 4, 255])?;
    let a = world.spawn()?;
    world.set_position(a, Position { x: 2, y: 0 })?;
    world.register(Schema {
        name: "pulse".into(),
        version: 3,
        fields: vec![
            Field {
                name: "说明".into(),
                kind: Kind::Text,
            },
            Field {
                name: "n".into(),
                kind: Kind::Int,
            },
            Field {
                name: "on".into(),
                kind: Kind::Bool,
            },
        ],
    })?;
    world.write(
        a,
        "pulse",
        3,
        Record::from([
            ("n".into(), Value::Int(i64::MAX)),
            ("on".into(), Value::Bool(true)),
            ("说明".into(), Value::Text("局部变化".into())),
        ]),
    )?;
    let initial = world.snapshot();
    save(&mut conn, "world-a", &world).await?;
    let duplicate = save(&mut conn, "world-a", &world).await.unwrap_err();
    assert!(
        matches!(duplicate, Error::Database(sqlx::Error::Database(ref e)) if e.is_unique_violation())
    );
    assert!(load(&mut conn, "world-b", 0).await?.is_none());

    world.advance_grid(|_, _, s| s.wrapping_add(1))?;
    world.despawn(a)?;
    let mut tx = conn.begin().await?;
    save(&mut tx, "world-a", &world).await?;
    tx.rollback().await?;
    assert_eq!(
        load(&mut conn, "world-a", 1).await?.unwrap().snapshot(),
        initial
    );
    save(&mut conn, "world-a", &world).await?;
    assert_eq!(
        load(&mut conn, "world-a", 0).await?.unwrap().snapshot(),
        initial
    );
    let mut restored = load(&mut conn, "world-a", 99).await?.unwrap();
    assert_eq!(restored.snapshot(), world.snapshot());
    assert!(restored.spawn()? > a);

    sqlx::query("UPDATE myworld_ecs_snapshots SET format_version = 42 WHERE tick = 1")
        .execute(&mut conn)
        .await?;
    assert!(matches!(
        load(&mut conn, "world-a", 1).await,
        Err(Error::InvalidState(_))
    ));
    Ok(())
}

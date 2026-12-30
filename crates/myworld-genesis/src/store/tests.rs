use super::{Backend, CREATE_GENESIS, Store};
use crate::{Provider, Result, start};
use myworld_postgres::{CREATE_TABLE, load, save};
use sqlx::{Connection, PgConnection};

fn connection(store: &mut Store) -> &mut PgConnection {
    let Backend::Postgres(conn) = &mut store.backend else {
        unreachable!()
    };
    conn
}

#[test]
#[ignore = "requires MYWORLD_TEST_DATABASE_URL for a temporary cluster"]
fn postgres_genesis_is_atomic_and_resumes_latest_checkpoint() -> Result<()> {
    let url = std::env::var("MYWORLD_TEST_DATABASE_URL")?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut conn = PgConnection::connect(&url).await?;
            sqlx::query("SET search_path TO pg_temp")
                .execute(&mut conn)
                .await?;
            for ddl in [CREATE_TABLE, CREATE_GENESIS] {
                sqlx::query(&ddl.replacen("CREATE TABLE", "CREATE TEMP TABLE", 1))
                    .execute(&mut conn)
                    .await?;
            }
            let id = "genesis";
            let mut store = Store::postgres(conn, id).await?;
            assert!(
                Store::postgres(PgConnection::connect(&url).await?, id)
                    .await
                    .is_err()
            );

            let create = || {
                let policy = serde_json::from_str(include_str!("../../examples/one.json"))?;
                let answers = include_str!("../../examples/one.jsonl")
                    .lines()
                    .map(str::to_owned)
                    .collect();
                Ok((policy, Provider::replay(answers)))
            };
            // Force failure after the tick-zero INSERT, during the archive UPDATE.
            sqlx::query(
                "ALTER TABLE myworld_genesis ADD CONSTRAINT pause CHECK(initial_tick IS NULL)",
            )
            .execute(connection(&mut store))
            .await?;
            assert!(start(&mut store, create).await.is_err());
            assert!(load(connection(&mut store), id, 0).await?.is_none());
            let pending = store.read().await?.unwrap();
            assert!(pending.pending());
            assert_eq!(pending.attempts().len(), 1);
            sqlx::query("ALTER TABLE myworld_genesis DROP CONSTRAINT pause")
                .execute(connection(&mut store))
                .await?;
            let mut world = start(&mut store, create).await?.engine;
            assert_eq!(world.world().tick(), 0);
            world.step()?;
            save(connection(&mut store), id, world.world()).await?;
            let resumed = start(&mut store, || panic!("must not call configurator")).await?;
            assert!(resumed.restored);
            assert_eq!(resumed.engine.world().snapshot(), world.world().snapshot());
            let other = include_str!("../../examples/two.jsonl")
                .lines()
                .nth(1)
                .unwrap();
            let mut other = myworld_core::rules::RuleEngine::from_json(other, &Default::default())?;
            other.step()?;
            other.step()?;
            save(connection(&mut store), id, other.world()).await?;
            assert!(store.verify().await.is_err());
            sqlx::query("DELETE FROM myworld_ecs_snapshots WHERE tick=2")
                .execute(connection(&mut store))
                .await?;
            store.verify().await?;
            // Simulate a stale or damaged genesis row.
            sqlx::query(
                "UPDATE myworld_ecs_snapshots SET cells=decode('000000','hex') WHERE tick=0",
            )
            .execute(connection(&mut store))
            .await?;
            assert!(
                start(&mut store, || panic!("must not regenerate"))
                    .await
                    .is_err()
            );
            sqlx::query("DELETE FROM myworld_genesis")
                .execute(connection(&mut store))
                .await?;
            assert!(
                start(&mut store, || panic!(
                    "must not overwrite orphaned snapshots"
                ))
                .await
                .is_err()
            );
            Ok(())
        })
}

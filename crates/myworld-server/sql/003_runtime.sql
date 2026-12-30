CREATE TABLE myworld_runtime (
    world_id text PRIMARY KEY REFERENCES myworld_genesis(world_id),
    revision bigint NOT NULL CHECK (revision >= 0),
    tick bigint NOT NULL CHECK (tick >= 0),
    state jsonb NOT NULL CHECK (jsonb_typeof(state) = 'object'),
    FOREIGN KEY (world_id, tick) REFERENCES myworld_ecs_snapshots(world_id,tick)
);

CREATE TABLE myworld_genesis (
    world_id text PRIMARY KEY CHECK (length(world_id) > 0),
    archive bytea NOT NULL,
    initial_tick bigint CHECK (initial_tick = 0),
    FOREIGN KEY (world_id, initial_tick) REFERENCES myworld_ecs_snapshots (world_id, tick)
);

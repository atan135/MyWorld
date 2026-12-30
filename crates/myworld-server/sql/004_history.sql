CREATE TABLE myworld_history (
    world_id text NOT NULL REFERENCES myworld_genesis(world_id),
    first_tick bigint NOT NULL CHECK (first_tick >= 0),
    frames jsonb NOT NULL CHECK (jsonb_typeof(frames) = 'array'),
    PRIMARY KEY (world_id, first_tick)
);

CREATE TABLE myworld_ecs_snapshots (
    world_id text NOT NULL CHECK (length(world_id) > 0),
    tick bigint NOT NULL CHECK (tick >= 0),
    format_version integer NOT NULL CHECK (format_version > 0),
    next_entity_id bigint NOT NULL CHECK (next_entity_id > 0),
    width integer NOT NULL CHECK (width > 0),
    height integer NOT NULL CHECK (height > 0),
    cells bytea NOT NULL CHECK (octet_length(cells) = width::bigint * height),
    entities jsonb NOT NULL CHECK (jsonb_typeof(entities) = 'array'),
    components jsonb NOT NULL CHECK (jsonb_typeof(components) = 'array'),
    PRIMARY KEY (world_id, tick)
);

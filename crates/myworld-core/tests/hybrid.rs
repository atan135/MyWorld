use myworld_core::{Column, Error, Position, Record, Schema, Value, World};
use serde_json::json;

#[test]
fn runtime_registration_after_first_tick_and_sparse_join_at_300_entities() {
    let mut world = World::new(100, 100, vec![0; 10_000]).unwrap();
    let ids: Vec<_> = (0..300).map(|_| world.spawn().unwrap()).collect();
    for (i, &id) in ids.iter().enumerate() {
        world
            .set_position(
                id,
                Position {
                    x: (i % 100) as i32,
                    y: (i / 100) as i32,
                },
            )
            .unwrap();
    }
    world.advance_grid(|_, _, v| v).unwrap();
    world.register(schema()).unwrap();
    for &id in ids.iter().rev().step_by(2) {
        world.write(id, "probe", 2, row(id.get())).unwrap();
    }
    for &id in ids.iter().step_by(3) {
        world.despawn(id).unwrap();
    }

    let restored = World::restore(world.snapshot()).unwrap();
    for state in [&world, &restored] {
        let t = state.table("probe").unwrap();
        let Some(Column::Int(counts)) = t.column("count") else {
            panic!("missing integer column")
        };
        assert_eq!(state.entities().count(), 200);
        assert_eq!(t.entities().len(), 100);
        assert_eq!(counts.len(), 100);
        for (&id, &n) in t.entities().iter().zip(counts) {
            assert_eq!(id.get(), n);
            let pos = state.position(id).unwrap();
            assert_eq!(i64::from(100 * pos.y + pos.x) + 1, n);
        }
    }
}

fn schema() -> Schema {
    serde_json::from_value(json!({
        "name": "probe", "version": 2,
        "fields": [
            {"name": "name", "kind": "text"},
            {"name": "count", "kind": "int"},
            {"name": "enabled", "kind": "bool"}
        ]
    }))
    .unwrap()
}

fn row(n: i64) -> Record {
    Record::from([
        ("count".into(), Value::Int(n)),
        ("enabled".into(), Value::Bool(n % 2 == 0)),
        ("name".into(), Value::Text(format!("节点{n}"))),
    ])
}

fn grid() -> World {
    World::new(3, 1, vec![9, 4, 4]).unwrap()
}

#[test]
fn existing_entity_can_gain_a_new_component_without_a_position() {
    let mut world = grid();
    let id = world.spawn().unwrap();
    assert_eq!(world.position(id), None);
    world.register(schema()).unwrap();
    world.write(id, "probe", 2, row(10)).unwrap();
    world.write(id, "probe", 2, row(11)).unwrap();
    let t = world.table("probe").unwrap();
    assert_eq!(t.entities(), &[id]);
    assert!(matches!(t.column("count"), Some(Column::Int(v)) if v == &[11]));
    assert_eq!(t.row(id), Some(row(11)));
    world.set_position(id, Position { x: 0, y: 0 }).unwrap();
    assert!(world.detach(id, "probe").unwrap());
    assert!(world.table("probe").unwrap().entities().is_empty());
    assert_eq!(world.position(id), Some(Position { x: 0, y: 0 }));
}

#[test]
fn invalid_record_is_rejected_before_any_column_changes() {
    let mut world = grid();
    world.register(schema()).unwrap();
    let id = world.spawn().unwrap();
    let empty = world.spawn().unwrap();
    world.write(id, "probe", 2, row(1)).unwrap();
    let original = world.snapshot();
    let mut missing = row(9);
    missing.remove("enabled");
    let mut extra = row(9);
    extra.insert("speed".into(), Value::Int(7));
    let mut wrong = row(9);
    wrong.insert("name".into(), Value::Bool(true));
    let mut nul = row(9);
    nul.insert("name".into(), Value::Text("x\0".into()));
    for bad in [missing, extra, wrong, nul] {
        for target in [id, empty] {
            assert!(matches!(
                world.write(target, "probe", 2, bad.clone()),
                Err(Error::InvalidField(_, _))
            ));
            assert_eq!(world.snapshot(), original);
        }
    }
    assert!(matches!(
        world.write(id, "probe", 1, row(10)),
        Err(Error::WrongVersion { .. })
    ));
    assert_eq!(world.snapshot(), original);
}

#[test]
fn registration_preserves_old_schema_and_reserves_native_names() {
    let mut world = grid();
    let mut duplicate = schema();
    duplicate.fields.push(duplicate.fields[0].clone());
    assert!(world.register(duplicate).is_err());
    for name in ["", "Position", "tick", "grid", "entity_id"] {
        let mut reserved = schema();
        reserved.name = name.to_owned();
        assert!(world.register(reserved).is_err());
    }
    world.register(schema()).unwrap();
    let mut changed = schema();
    changed.version += 1;
    assert!(matches!(
        world.register(changed),
        Err(Error::DuplicateComponent(_))
    ));
    assert_eq!(world.table("probe").unwrap().schema(), &schema());
}

#[test]
fn swap_removal_preserves_every_link_and_does_not_recycle_ids() {
    let mut world = grid();
    world.register(schema()).unwrap();
    let mut ids = Vec::new();
    for x in 0..3 {
        let id = world.spawn().unwrap();
        ids.push(id);
        world.set_position(id, Position { x, y: 0 }).unwrap();
    }
    // Intentionally use a different physical insertion order for the two stores.
    for &id in ids.iter().rev() {
        world.write(id, "probe", 2, row(id.get())).unwrap();
    }
    world.despawn(ids[1]).unwrap();
    for (x, id) in [(0, ids[0]), (2, ids[2])] {
        assert_eq!(world.position(id), Some(Position { x, y: 0 }));
        assert_eq!(world.table("probe").unwrap().row(id), Some(row(id.get())));
    }
    assert_eq!(world.positions().count(), 2);
    assert!(matches!(
        world.write(ids[1], "probe", 2, row(0)),
        Err(Error::UnknownEntity(_))
    ));
    world.despawn(ids[2]).unwrap();
    let mut restored = World::restore(world.snapshot()).unwrap();
    assert!(restored.spawn().unwrap() > ids[2]);
}

#[test]
fn snapshot_order_is_independent_of_physical_record_order() {
    let mut world = grid();
    world.register(schema()).unwrap();
    let a = world.spawn().unwrap();
    let b = world.spawn().unwrap();
    world.write(b, "probe", 2, row(i64::MAX)).unwrap();
    world.write(a, "probe", 2, row(i64::MIN)).unwrap();
    world.advance_grid(|_, _, s| s).unwrap();
    let snapshot = world.snapshot();
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    let restored = World::restore(serde_json::from_slice(&bytes).unwrap()).unwrap();
    assert_eq!(restored.table("probe").unwrap().entities(), &[a, b]);
    assert_eq!(bytes, serde_json::to_vec(&restored.snapshot()).unwrap());
    assert_eq!(restored.tick(), 1);
}

#[test]
fn restore_rejects_invalid_references_and_duplicates() {
    let mut world = grid();
    let id = world.spawn().unwrap();
    world.register(schema()).unwrap();
    world.write(id, "probe", 2, row(1)).unwrap();
    let mut orphan = world.snapshot();
    orphan.entities.clear();
    assert!(matches!(
        World::restore(orphan),
        Err(Error::UnknownEntity(_))
    ));
    let mut duplicate = world.snapshot();
    duplicate.components[0].rows.push((id, row(2)));
    assert!(World::restore(duplicate).is_err());
    let mut bad_id = world.snapshot();
    bad_id.next_id = id.get();
    assert!(World::restore(bad_id).is_err());
    let mut incompatible = world.snapshot();
    incompatible.format += 1;
    assert!(World::restore(incompatible).is_err());
}

#[test]
fn grid_step_uses_one_snapshot_and_rejects_out_of_bounds() {
    assert!(World::new(3, 2, vec![4; 5]).is_err());
    assert!(World::new(-1, 1, vec![]).is_err());
    let mut world = grid();
    let id = world.spawn().unwrap();
    for p in [
        Position { x: -1, y: 0 },
        Position { x: 3, y: 0 },
        Position { x: 0, y: 1 },
    ] {
        assert!(world.set_position(id, p).is_err());
        assert!(world.set_cell(p, 9).is_err());
        assert_eq!(world.cell(p), None);
    }
    world
        .advance_grid(|w, p, old| {
            if w.cell(Position { x: p.x - 1, y: p.y }) == Some(9) {
                9
            } else {
                old
            }
        })
        .unwrap();
    assert_eq!(world.cells(), &[9, 9, 4]);
    assert_eq!(world.tick(), 1);
}

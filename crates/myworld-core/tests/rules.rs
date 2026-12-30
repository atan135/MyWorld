use myworld_core::{
    Kind, Position, Value, World,
    rules::{BudgetKind, Operators, RuleEngine, RuleError, StepBudget},
};
use serde_json::{Value as Json, json};

const HYBRID: &str = include_str!("../examples/hybrid.json");
const ALTERNATE: &str = include_str!("../examples/alternate.json");
const OSCILLATOR: &str = include_str!("../examples/oscillator.json");

fn engine(doc: Json) -> RuleEngine {
    RuleEngine::from_json(&doc.to_string(), &Operators::default()).unwrap()
}

fn alternate() -> Json {
    serde_json::from_str(ALTERNATE).unwrap()
}

fn flat(rules: Json) -> Json {
    json!({"width":1,"height":1,"cells":[0],"program":{"version":1,"rules":rules}})
}

fn rule(id: &str, effects: Json) -> Json {
    json!({"id":id,"target":{"scope":"cells"},"when":[],"effects":effects})
}

fn entity_rule(id: &str, effects: Json) -> Json {
    let mut r = rule(id, effects);
    r["target"] = json!({"scope":"entities","component":"alternate","version":1});
    r
}

fn set(n: i64) -> Json {
    json!({"op":"set_cell","value":n})
}
fn delta(n: i64) -> Json {
    json!({"op":"add_field","field":"score","value":n})
}

fn score(engine: &RuleEngine) -> Value {
    let table = engine.world().table("alternate").unwrap();
    table.row(table.entities()[0]).unwrap()["score"].clone()
}

#[test]
fn per_step_quotas_roll_back_the_entire_batch_and_can_be_raised() {
    let mut doc = flat(json!([rule("paint", json!([set(42)]))]));
    doc["width"] = json!(2);
    doc["cells"] = json!([0, 0]);
    let mut e = engine(doc);
    let before = e.world().snapshot();
    for (work, writes, expected) in [(3, 2, BudgetKind::Work), (4, 1, BudgetKind::Writes)] {
        assert!(matches!(e.step_with_budget(StepBudget{work,writes}),
            Err(RuleError::Budget { tick:1,kind }) if kind==expected));
        assert_eq!(e.world().snapshot(), before);
    }
    let report = e
        .step_with_budget(StepBudget { work: 4, writes: 2 })
        .unwrap();
    assert_eq!((report.tick, report.accepted), (1, 2));
    assert_eq!(e.world().cells(), [42, 42]);
}

#[test]
fn limits_reject_oversized_programs_and_roll_back_oversized_steps() {
    let mut doc = flat(json!([rule("fill", json!([set(42)]))]));
    doc["program"]["rules"][0]["when"] = json!(vec![true; 4097]);
    let err = RuleEngine::from_json(&doc.to_string(), &Operators::default()).unwrap_err();
    assert!(err.to_string().contains("budget"));
    doc["program"]["rules"][0]["when"] = json!([]);
    doc["width"] = json!(100_001);
    doc["cells"] = json!(vec![0u8; 100_001]);
    let mut e = engine(doc);
    assert!(e.step().unwrap_err().to_string().contains("write budget"));
    assert_eq!(e.world().tick(), 0);
    assert!(e.world().cells().iter().all(|&s| s == 0));
}

#[test]
fn a_delayed_rule_can_be_activated_and_loaded_from_a_snapshot() {
    let mut doc = flat(json!([
        rule(
            "wake",
            json!([{"op":"set_enabled","rule":"change","value":true}])
        ),
        rule("change", json!([set(5)]))
    ]));
    doc["program"]["rules"][1]["enabled"] = json!(false);
    let mut e = engine(doc);
    e.step().unwrap();
    assert_eq!(e.world().cells(), &[0]);
    let mut state = e.world().snapshot();
    let mut active = RuleEngine::resume(
        World::restore(state.clone()).unwrap(),
        &Operators::default(),
    )
    .unwrap();
    active.step().unwrap();
    assert_eq!(active.world().cells(), &[5]);
    state
        .components
        .iter_mut()
        .find(|t| t.schema.name == "myworld.rule")
        .unwrap()
        .rows
        .pop();
    assert!(matches!(
        RuleEngine::resume(World::restore(state).unwrap(), &Operators::default()),
        Err(RuleError::Storage(_))
    ));
}

#[test]
fn both_original_scenarios_preserve_their_results() {
    for (input, expected) in [(HYBRID, [2, 9, 2]), (ALTERNATE, [2, 4, 2])] {
        let mut e = RuleEngine::from_json(input, &Operators::default()).unwrap();
        let report = e.step().unwrap();
        assert_eq!(report.tick, 1);
        assert_eq!(e.world().cells(), expected);
        assert_eq!(e.rules().count(), 3);
    }
}

#[test]
fn name_threshold_operator_and_output_all_come_from_the_file() {
    let mut doc = alternate();
    doc["width"] = json!(2);
    doc["height"] = json!(2);
    doc["cells"] = json!([4, 4, 9, 4]);
    doc["schemas"][0]["fields"][0]["name"] = json!("limit");
    let values = &mut doc["entities"][0]["components"][0]["values"];
    values.as_object_mut().unwrap().remove("threshold");
    values["limit"] = json!(1);
    let cond = &mut doc["program"]["rules"][0]["when"][2];
    cond["args"][1]["field"] = json!("limit");
    doc["program"]["rules"][0]["effects"][0]["value"] = json!({"field":"score"});
    let mut four = engine(doc.clone());
    doc["program"]["rules"][0]["when"][2]["args"][0]["op"] = json!("count8");
    let mut eight = engine(doc);
    four.step().unwrap();
    eight.step().unwrap();
    assert_eq!(four.world().cells(), &[4, 4, 2, 4]);
    assert_eq!(eight.world().cells(), &[4, 23, 2, 4]);
}

#[test]
fn six_pre_step_inputs_build_the_oscillator_from_an_empty_grid() {
    let mut doc: Json = serde_json::from_str(OSCILLATOR).unwrap();
    doc["cells"] = json!([7, 7, 7, 7, 7, 7, 7, 7, 7]);
    let mut e = engine(doc);
    // The experiment in docs/rules.md supplies these actions. No agent or scheduler is simulated.
    for (step, x, y, action) in [
        (0, 0, 0, 17),
        (3, 1, 0, 17),
        (6, 2, 0, 17),
        (9, 0, 1, 17),
        (12, 2, 0, 42),
        (15, 1, 1, 17),
    ] {
        assert_eq!(e.world().tick(), step);
        let pos = Position { x, y };
        let next = match (action, e.world().cell(pos)) {
            (17, Some(7)) => 4,
            (42, Some(4)) => 9,
            _ => panic!("unexpected action or state at step {step}"),
        };
        e.set_cell(pos, next).unwrap();
        for _ in 0..3 {
            e.step().unwrap();
        }
    }
    let sample = RuleEngine::from_json(OSCILLATOR, &Operators::default()).unwrap();
    assert_eq!(e.world().tick(), 18);
    assert_eq!(e.world().cells(), sample.world().cells());
}

#[test]
fn oscillator_reproduces_the_four_documented_frames_without_same_step_cascades() {
    let mut e = RuleEngine::from_json(OSCILLATOR, &Operators::default()).unwrap();
    let frames = [
        [9, 2, 9, 4, 4, 7, 7, 7, 7],
        [2, 4, 2, 9, 4, 7, 7, 7, 7],
        [4, 4, 4, 2, 9, 7, 7, 7, 7],
        [4, 9, 4, 4, 2, 7, 7, 7, 7],
    ];
    for i in 1..=10000 {
        e.step().unwrap();
        assert_eq!(e.world().cells(), frames[i % 4]);
    }
}

#[test]
fn rule_entities_can_disable_each_other_only_for_the_next_step() {
    let doc = flat(json!([
        rule("a", json!([{"op":"set_enabled","rule":"b","value":false}])),
        rule("b", json!([{"op":"set_enabled","rule":"a","value":false}]))
    ]));
    let mut e = engine(doc);
    assert_eq!(e.step().unwrap().accepted, 2);
    let states: Vec<_> = e.rules().map(|(_, id, enabled)| (id, enabled)).collect();
    assert!(states.iter().all(|(_, on)| !on));
    let world = World::restore(e.world().snapshot()).unwrap();
    let mut restored = RuleEngine::resume(world, &Operators::default()).unwrap();
    assert_eq!(
        restored
            .rules()
            .map(|(_, id, enabled)| (id, enabled))
            .collect::<Vec<_>>(),
        states
    );
    assert_eq!(restored.step().unwrap().matches, 0);
}

#[test]
fn every_uses_the_step_being_committed_and_unknown_positions_do_not_match() {
    let mut doc = alternate();
    let mut r = entity_rule(
        "periodic",
        json!([
            {"op":"set_field","field":"score","value":{"op":"add","args":[{"op":"tick"},{"field":"score"}]}},
            {"op":"set_field","field":"label","value":"seen"},
            {"op":"set_field","field":"enabled","value":false},
            {"op":"set_cell","value":{"field":"score"}}
        ]),
    );
    r["every"] = json!(2);
    r["when"] = json!([{"field":"enabled"},{"op":"eq","args":[{"field":"label"},"波动"]}]);
    doc["program"]["rules"] = json!([r]);
    let mut unplaced = doc["entities"][0].clone();
    unplaced.as_object_mut().unwrap().remove("position");
    doc["entities"].as_array_mut().unwrap().push(unplaced);
    let mut e = engine(doc);
    assert_eq!(e.step().unwrap().matches, 0);
    assert_eq!(e.step().unwrap().matches, 1);
    assert_eq!(score(&e), Value::Int(25));
    assert_eq!(e.world().cells(), &[9, 23, 9]); // RHS read the old field.
    e.step().unwrap();
    assert_eq!(e.step().unwrap().matches, 0);
}

#[test]
fn invalid_documents_fail_at_load_even_if_the_rule_is_disabled() {
    let a = &alternate()["program"]["rules"][0];
    let cases = [
        ("/program/version", json!(2), "version"),
        (
            "/program/rules/0/target/component",
            json!("absent"),
            "unknown component",
        ),
        ("/program/rules/0/target/version", json!(3), "version"),
        (
            "/program/rules/0/target/component",
            json!("myworld.rule"),
            "internal",
        ),
        (
            "/program/rules/0/when/0",
            json!({"field":"n/a"}),
            "unknown field",
        ),
        (
            "/program/rules/0/when/0",
            json!({"field":"score"}),
            "expected Bool",
        ),
        (
            "/program/rules/0/when/0",
            json!({"op":"shell"}),
            "unknown operator",
        ),
        (
            "/program/rules/0/when/0",
            json!({"op":"eq","args":[true,1]}),
            "arguments",
        ),
        (
            "/program/rules/0/when/0",
            json!({"op":"not","args":[true,false]}),
            "arguments",
        ),
        (
            "/program/rules/0/when/0",
            json!({"op":"cell","typo":1}),
            "unexpected",
        ),
        (
            "/program/rules/0/effects",
            json!([{"op":"set_enabled","rule":"no","value":true}]),
            "unknown rule",
        ),
        (
            "/program/rules/0/effects",
            json!([{"op":"set_field","field":"score","value":"abc"}]),
            "expected Int",
        ),
        (
            "/program/rules/0/effects",
            json!([{"op":"add_field","field":"label","value":1}]),
            "integer",
        ),
        (
            "/program/rules/0/effects",
            json!([set(1), set(2)]),
            "duplicate",
        ),
        ("/program/rules/0/effects", json!([set(-1)]), "0..255"),
        ("/program/rules/0/effects", json!([set(256)]), "0..255"),
        ("/program/rules/0/every", json!(0), "every"),
        ("/program/rules", json!([a, a]), "duplicate"),
        ("/program/conflict", json!("random"), "seed"),
    ];
    for (path, invalid, reason) in cases {
        let mut doc = alternate();
        doc["program"]["rules"][0]["enabled"] = json!(false);
        doc["program"]["rules"][0]["every"] = json!(1);
        *doc.pointer_mut(path).unwrap() = invalid;
        let err = RuleEngine::from_json(&doc.to_string(), &Operators::default()).unwrap_err();
        assert!(err.to_string().contains(reason), "{path}: {err}");
    }
}

#[test]
fn invalid_expression_reports_rule_and_nested_argument_path() {
    let mut doc = alternate();
    doc["program"]["rules"][0]["when"][2]["args"][1]["field"] = json!("typo");
    let err = RuleEngine::from_json(&doc.to_string(), &Operators::default()).unwrap_err();
    assert!(
        err.to_string().contains("rule[activate].when[2].args[1]"),
        "{err}"
    );
}

#[test]
fn failed_evaluation_leaves_tick_cells_and_components_unmodified() {
    let mut doc = alternate();
    doc["program"]["rules"] = json!([
        rule("a", json!([set(8)])),
        entity_rule(
            "b",
            json!([delta(1),{"op":"set_cell","value":{"op":"add","args":[250,{"field":"score"}]}}])
        )
    ]);
    let mut e = engine(doc);
    let previous = e.world().snapshot();
    assert!(matches!(
        e.step(),
        Err(RuleError::Execution { tick: 1, .. })
    ));
    assert_eq!(e.world().snapshot(), previous);
}

#[test]
fn priority_and_cancel_respect_atomic_groups() {
    let mut doc = alternate();
    doc["program"]["rules"] = json!([
        entity_rule("low", json!([set(1), delta(4)])),
        entity_rule("high", json!([set(2)]))
    ]);
    doc["program"]["rules"][1]["priority"] = json!(3);
    for (mode, atomic, expected, delta) in [
        ("priority", true, 2, 0),
        ("priority", false, 2, 4),
        ("cancel", true, 4, 0),
        ("cancel", false, 4, 4),
        ("merge", true, 4, 0),
    ] {
        doc["program"]["conflict"] = json!(mode);
        doc["program"]["rules"][0]["atomic"] = json!(atomic);
        let mut e = engine(doc.clone());
        e.step().unwrap();
        assert_eq!(e.world().cells()[1], expected);
        assert_eq!(score(&e), Value::Int(23 + delta));
    }
}

#[test]
fn merge_folds_before_range_check_and_overflow_rolls_back() {
    let mut doc = alternate();
    doc["program"]["conflict"] = json!("merge");
    doc["program"]["rules"] = json!([
        entity_rule("a", json!([delta(i64::MAX)])),
        entity_rule("b", json!([delta(-30)]))
    ]);
    let mut e = engine(doc.clone());
    assert_eq!(e.step().unwrap().accepted, 2);
    assert_eq!(score(&e), Value::Int(i64::MAX - 7));
    let previous = e.world().snapshot();
    assert!(matches!(e.step(), Err(RuleError::Overflow(2))));
    assert_eq!(e.world().snapshot(), previous);
}

#[test]
fn seeded_random_is_replayable_after_restore_and_reordering() {
    let mut doc = flat(json!([
        rule("a", json!([set(1)])),
        rule("b", json!([set(2)]))
    ]));
    doc["program"]["conflict"] = json!("random");
    doc["program"]["seed"] = json!(42);
    let mut a = engine(doc.clone());
    doc["program"]["rules"].as_array_mut().unwrap().reverse();
    let mut b = engine(doc);
    let mut winners = std::collections::BTreeSet::new();
    for t in 1..=40 {
        if t == 17 {
            b = RuleEngine::resume(
                World::restore(b.world().snapshot()).unwrap(),
                &Operators::default(),
            )
            .unwrap();
        }
        assert_eq!(a.step().unwrap(), b.step().unwrap());
        assert_eq!(a.world().cells(), b.world().cells());
        winners.insert(a.world().cells()[0]);
    }
    assert_eq!(winners.len(), 2);
}

#[test]
fn trusted_operators_bind_once_and_bad_return_types_abort() {
    let mut ops = Operators::default();
    ops.register("custom", &[Kind::Int], Kind::Int, |ctx, args| {
        assert_eq!(ctx.position, Position { x: 0, y: 0 });
        Ok(args[0].clone())
    })
    .unwrap();
    let doc = flat(json!([rule(
        "extension",
        json!([
            {"op":"set_cell","value":{"op":"custom","args":[7]}}
        ])
    )]))
    .to_string();
    let mut e = RuleEngine::from_json(&doc, &ops).unwrap();
    drop(ops);
    e.step().unwrap();
    assert_eq!(e.world().cells(), &[7]);
    let mut ops = Operators::default();
    assert!(RuleEngine::resume(World::restore(e.world().snapshot()).unwrap(), &ops).is_err());
    ops.register("custom", &[Kind::Int], Kind::Int, |_, _| {
        Ok(Value::Bool(true))
    })
    .unwrap();
    let mut bad = RuleEngine::from_json(&doc, &ops).unwrap();
    assert!(bad.step().is_err());
    assert_eq!(bad.world().tick(), 0);
}

#[test]
fn colocated_entities_resolve_by_logical_id_after_row_reordering() {
    let mut doc = alternate();
    let mut other = doc["entities"][0].clone();
    other["components"][0]["values"]["score"] = json!(8);
    doc["entities"].as_array_mut().unwrap().push(other);
    doc["program"]["conflict"] = json!("priority");
    doc["program"]["rules"] = json!([entity_rule(
        "claim",
        json!([{"op":"set_cell","value":{"field":"score"}}])
    )]);
    let mut snapshot = engine(doc).world().snapshot();
    snapshot.components.reverse();
    for t in &mut snapshot.components {
        t.rows.reverse();
    }
    let mut e =
        RuleEngine::resume(World::restore(snapshot).unwrap(), &Operators::default()).unwrap();
    assert_eq!(e.step().unwrap().accepted, 1);
    assert_eq!(e.world().cells(), &[9, 23, 9]);
}

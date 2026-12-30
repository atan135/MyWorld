use myworld_genesis::{Archive, Origin, Policy, Provider, Result, Store, start};
use serde_json::{Value, json};
use std::{fs, future::Future};

const ONE: &str = include_str!("../examples/one.json");
const TWO: &str = include_str!("../examples/two.json");
const FIRST: &str = include_str!("../examples/one.jsonl");
const SECOND: &str = include_str!("../examples/two.jsonl");

fn run(f: impl Future<Output = Result<()>>) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(f)
}
fn policy(input: &str) -> Policy {
    serde_json::from_str(input).unwrap()
}
fn replay(lines: &str) -> Provider {
    Provider::replay(lines.lines().map(str::to_owned).collect())
}

#[test]
fn two_worlds_repair_different_failures_and_start_at_tick_zero() -> Result<()> {
    for (input, lines, issue, expected) in [
        (ONE, FIRST, "unknown operator", 4),
        (TWO, SECOND, "probe both", 9),
    ] {
        let mut archive = Archive::new("public", policy(input), Origin::Replay)?;
        let request = archive.request()?;
        assert!(request["previous"].is_null());
        assert!(
            request["context"]["operators"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["op"] == "count4")
        );
        let mut answers = lines.lines();
        archive.submit(answers.next().unwrap().into())?;
        let retry = archive.request()?;
        assert_eq!(retry["attempt"], 2);
        assert!(
            retry["previous"]["review"]["rejection"]
                .as_str()
                .unwrap()
                .contains(issue)
        );
        archive.submit(answers.next().unwrap().into())?;
        assert_eq!(archive.attempts()[1].review.trials.len(), 5);
        assert!(archive.request().is_err());
        assert!(archive.submit("{}".into()).is_err());
        let mut engine = archive.initial("public")?;
        assert_eq!(engine.world().tick(), 0);
        assert_eq!(engine.world().cells(), &[9, 4, 9]);
        engine.step()?;
        assert_eq!(engine.world().cells(), &[2, expected, 2]);
    }
    Ok(())
}

#[test]
fn interruptions_resume_but_existing_world_never_asks_again() -> Result<()> {
    run(async {
        let dir = tempfile::tempdir()?;
        assert!(Store::directory(dir.path(), "../x").is_err());
        let mut store = Store::directory(dir.path(), "one")?;
        assert!(Store::directory(dir.path(), "one").is_err());
        assert!(
            start(&mut store, || Ok((
                policy(ONE),
                replay(FIRST.lines().next().unwrap())
            )))
            .await
            .is_err()
        );
        let a = store.read().await?.unwrap();
        assert!(a.pending());
        assert_eq!(a.attempts().len(), 1);
        drop(store);
        let mut store = Store::directory(dir.path(), "one")?;
        assert!(
            start(&mut store, || Ok((policy(TWO), replay(SECOND))))
                .await
                .is_err()
        );
        let created = start(&mut store, || Ok((policy(ONE), replay(FIRST)))).await?;
        assert!(!created.restored);
        assert_eq!(created.attempts, 2);
        let path = dir.path().join("world-one.json");
        let before = fs::read(&path)?;
        let again = start(&mut store, || panic!("must not call configurator")).await?;
        assert!(again.restored);
        assert_eq!(
            created.engine.world().snapshot(),
            again.engine.world().snapshot()
        );
        assert_eq!(before, fs::read(&path)?);
        let mut corrupted: Value = serde_json::from_slice(&before)?;
        corrupted["attempts"][1]["review"]["trials"][0]["matches"] = json!(99999);
        fs::write(&path, serde_json::to_vec(&corrupted)?)?;
        assert!(
            start(&mut store, || panic!("must not regenerate"))
                .await
                .is_err()
        );
        fs::write(&path, b"{")?;
        assert!(
            start(&mut store, || panic!("must not regenerate"))
                .await
                .is_err()
        );
        fs::remove_file(&path)?;
        assert!(
            start(&mut store, || panic!("missing archive"))
                .await
                .is_err()
        );
        Ok(())
    })
}

#[test]
fn duplicate_operator_names_are_rejected_even_when_the_last_is_valid() -> Result<()> {
    let mut archive = Archive::new("ambiguous", policy(ONE), Origin::Replay)?;
    let answer = FIRST
        .lines()
        .nth(1)
        .unwrap()
        .replace(r#""op":"count4""#, r#""op":"count8","op":"count4""#);
    archive.submit(answer)?;
    assert!(
        archive.attempts()[0]
            .review
            .rejection
            .as_ref()
            .unwrap()
            .contains("duplicate JSON property")
    );
    Ok(())
}

#[test]
fn rejected_series_is_final_and_preserved() -> Result<()> {
    run(async {
        let dir = tempfile::tempdir()?;
        let mut store = Store::directory(dir.path(), "exhausted")?;
        assert!(
            start(&mut store, || Ok((policy(ONE), replay("not JSON\n{}\n[]"))))
                .await
                .is_err()
        );
        let a = store.read().await?.unwrap();
        assert!(!a.accepted() && !a.pending());
        assert_eq!(a.attempts().len(), 3);
        assert!(a.initial("exhausted").is_err());
        assert!(
            start(&mut store, || panic!("must not retry"))
                .await
                .is_err()
        );
        Ok(())
    })
}

#[test]
fn malformed_policy_runtime_errors_and_limits_fail_before_publication() -> Result<()> {
    let mut p = policy(ONE);
    p.probes[0].expect[0].x = 4;
    assert!(p.validate().is_err());
    p = policy(ONE);
    p.max_attempts = 0;
    assert!(p.validate().is_err());
    let mut a = Archive::new("trial", policy(ONE), Origin::Replay)?;
    let valid = FIRST.lines().nth(1).unwrap();
    let mut overflow: Value = serde_json::from_str(valid)?;
    overflow["program"]["rules"][1]["effects"][0]["value"] = json!({"op":"add","args":[255,1]});
    a.submit(overflow.to_string())?;
    let message = &a.attempts()[0].review.rejection;
    assert!(message.as_ref().unwrap().contains("trial natural, step 1"));
    a.submit(valid.replace("[9,4,9]", "[9,7,9]"))?;
    assert!(
        a.attempts()[1]
            .review
            .rejection
            .as_ref()
            .unwrap()
            .contains("initial grid")
    );
    assert!(a.submit("z".repeat(262145)).is_err());
    a.submit(valid.into())?;
    assert!(a.initial("other").is_err());
    assert_eq!(a.initial("trial")?.world().tick(), 0);
    Ok(())
}

#[test]
fn optional_probes_allow_unconstrained_quiet_worlds() -> Result<()> {
    let mut p = policy(ONE);
    p.initial = None;
    p.probes.clear();
    p.brief = "A quiet world".into();
    let mut a = Archive::new("quiet", p, Origin::Replay)?;
    let mut scenario: Value = serde_json::from_str(FIRST.lines().nth(1).unwrap())?;
    scenario["cells"] = json!([7, 7, 7]);
    a.submit(scenario.to_string())?;
    assert_eq!(a.initial("quiet")?.world().cells(), &[7, 7, 7]);
    Ok(())
}

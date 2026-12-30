//! The executable knows how to load and run a world, not which states trigger a change.
use myworld_core::{
    World,
    rules::{Operators, RuleEngine},
};
use std::{env, error::Error, fs, process::ExitCode};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let ops = Operators::default();
    let mut args = env::args_os().skip(1).peekable();
    if args.next_if(|arg| arg == "--operators").is_some() {
        if args.next().is_some() {
            return Err("usage: hybrid --operators".into());
        }
        let rows: Vec<_> = ops.signatures().map(|(op, inputs, output)|
            serde_json::json!({"op":op, "inputs":inputs, "output":output})
        ).collect();
        println!("{}", serde_json::to_string(&rows)?);
        return Ok(());
    }
    let check = args.next_if(|arg| arg == "--check").is_some();
    let input = match args.next() {
        None if check => return Err("usage: hybrid --check FILE".into()),
        Some(path) => fs::read_to_string(path)?,
        None => include_str!("hybrid.json").to_owned(),
    };
    if check && args.peek().is_some() {
        return Err("usage: hybrid --check FILE".into());
    }
    let steps: u32 = args
        .next()
        .map(|s| s.to_string_lossy().parse())
        .transpose()?
        .unwrap_or(1);
    if args.next().is_some() {
        return Err("usage: hybrid [--operators | --check FILE | FILE [STEPS]]".into());
    }
    let mut engine = RuleEngine::from_json(&input, &ops)?;
    if check {
        println!(
            "valid rules={} tick={}",
            engine.rules().count(),
            engine.world().tick()
        );
        return Ok(());
    }
    println!("tick=0 cells={:?}", engine.world().cells());
    for i in 0..steps {
        // Verify continuation at the final requested step without secretly running one extra tick.
        let resumed = if i == steps - 1 {
            let snapshot = engine.world().snapshot();
            let restored =
                World::restore(serde_json::from_slice(&serde_json::to_vec(&snapshot)?)?)?;
            let copy = RuleEngine::resume(restored, &ops)?;
            assert_eq!(copy.world().snapshot(), snapshot);
            Some(copy)
        } else {
            None
        };
        let report = engine.step()?;
        println!(
            "tick={} cells={:?} matches={} accepted={}/{}",
            report.tick,
            engine.world().cells(),
            report.matches,
            report.accepted,
            report.proposed
        );
        if let Some(mut copy) = resumed {
            assert_eq!(report, copy.step()?);
            assert_eq!(engine.world().snapshot(), copy.world().snapshot());
            println!("snapshot=ok next_step=ok");
        }
    }
    Ok(())
}

//! These arrangements are experiments, not part of the starting landscape.
use super::{
    Action, Command, Limits, Operators, Position, Result, Room, RuleEngine, Runtime, action, inbox,
    view,
};
use crate::{growth, isles};

const MAKER: &str = "g1-ash";

fn limits() -> Limits {
    serde_json::from_str(include_str!("../../examples/growth-limits.json")).unwrap()
}

fn at(room: &Room, x: i32, y: i32) -> u8 {
    room.engine.world().cell(Position { x, y }).unwrap()
}

fn target(room: &Room) -> [u8; 3] {
    [(40, 16), (41, 16), (41, 17)].map(|(x, y)| at(room, x, y))
}

// Walk to each tile, installing only passive materials. All construction goes
// through normal action validation, movement, cooldowns and settlement.
fn construction(connected: bool) -> Vec<Action> {
    let (mut x, mut y) = (38i32, 24i32);
    let mut actions = vec![];
    let mut install = |tx: i32, ty: i32, codes: &[u32]| {
        while y != ty {
            let dy = (ty - y).signum();
            actions.push(Action::Move { dx: 0, dy });
            y += dy;
        }
        while x != tx {
            let dx = (tx - x).signum();
            actions.push(Action::Move { dx, dy: 0 });
            x += dx;
        }
        actions.extend(codes.iter().map(|&code| Action::Operate { code, x, y }));
    };
    // # is inert, s is 40, f is 41. A, B, C start empty.
    //     #s#
    // ---->ABs
    //     f.Cs
    //      #s#
    for (x, y) in [(39, 15), (41, 15), (42, 18), (40, 18)] {
        install(x, y, &[17, 63]);
    }
    for (x, y) in [(41, 18), (42, 17), (42, 16), (40, 15)] {
        install(x, y, &[72]);
    }
    install(39, 17, &[72, 72]);
    for x in (32..=39).rev() {
        if connected || x != 35 {
            install(x, 16, &[55]);
        }
    }
    actions
}

async fn run_factory(connected: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::growth(dir.path(), "assembly", 1).await?;
    rt.apply_limits(limits())?;
    for cmd in construction(connected) {
        let t = rt.room.state.tick + 1;
        rt.room.handle(MAKER, action(t as u64, t, cmd))?;
        rt.advance().await?;
        assert_eq!(rt.room.state.tick, t);
    }
    assert_eq!(target(&rt.room), [0; 3]);
    let local = view(&mut rt.room, MAKER);
    assert_eq!(local["position"], serde_json::json!({"x":32,"y":16}));
    assert!(
        local["cells"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["x"].as_i64().unwrap() < 40)
    );
    let t = rt.room.state.tick + 1;
    let spark = Action::Operate {
        code: 42,
        x: 32,
        y: 16,
    };
    rt.room.handle(MAKER, action(t as u64, t, spark))?;
    rt.advance().await?;
    let receipt = inbox(&mut rt.room, MAKER);
    assert!(
        receipt["plans"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["status"] == "settled")
    );
    // No more explorer commands. Recover in the middle of assembly and hand
    // off the world after the input severs itself.
    for dt in 1..=43 {
        if dt == 8 {
            drop(rt);
            rt = Runtime::growth(dir.path(), "assembly", 1).await?;
            rt.apply_limits(limits())?;
        }
        if dt == 12 {
            assert!(rt.handoff(2).await?);
            assert_eq!(rt.room.handle(MAKER, Command::Inbox), Err("unauthorized"));
        } else {
            rt.advance().await?;
            assert!(rt.room.state.history.current().events.is_empty());
        }
        assert_eq!(rt.room.state.tick, t + dt);
        let expected = match dt {
            _ if !connected || dt < 7 => [0; 3],
            7 => [24, 0, 0],
            _ => [[23, 25, 24], [24, 23, 25], [25, 24, 23]][dt as usize % 3],
        };
        assert_eq!(target(&rt.room), expected, "dt={dt}");
        if connected && dt >= 7 {
            assert_eq!(at(&rt.room, 39, 16), 0);
        }
    }
    let old = rt.watch(Some(t + 7)).await?;
    let frame = old["frames"].as_array().unwrap().last().unwrap();
    assert_eq!(frame["tick"], t + 7);
    assert_eq!(frame["cells"][16 * 85 + 40], if connected { 24 } else { 0 });
    assert_eq!(frame["generation"], 1);
    assert!(frame["events"].as_array().unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn remote_pulse_builds_an_independent_oscillator_only_with_an_intact_feed() -> Result<()> {
    run_factory(true).await?;
    run_factory(false).await
}

fn bench(cells: [[u8; 16]; 8]) -> Result<Room> {
    let mut profile = growth::profile(1)?;
    profile.residents = isles::profile_for(1, 500, &[("ash", 8, 6)])?.residents;
    let scenario = growth::scenario(16, 8, cells.into_iter().flatten().collect(), 4);
    let engine = RuleEngine::from_json(&scenario.to_string(), &Operators::default())?;
    Room::fresh("bench", engine, profile)
}

#[test]
fn a_wave_extends_the_line_and_restores_transmission_after_a_cut() -> Result<()> {
    for supported in [true, false] {
        let mut cells = [[0; 16]; 8];
        cells[4][4] = 7;
        cells[4][5..=12].fill(40);
        cells[4][13] = 7;
        cells[5][2..=4].copy_from_slice(&[25, 24, 23]);
        cells[6][2] = 23;
        cells[5][13] = 30;
        if !supported {
            // Supply an existing conductor at the unsupported site. Both lines
            // must carry the same signal before the identical damage.
            cells[4][8] = 7;
            cells[5][8] = 23;
        }
        let mut room = bench(cells)?;
        let mut flips = vec![];
        for t in 1..=34 {
            let old = at(&room, 13, 5);
            if t == 12 {
                assert_eq!(at(&room, 8, 5), 24);
                let cut = Action::Operate {
                    code: 55,
                    x: 8,
                    y: 5,
                };
                room.handle(MAKER, action(1, t, cut))?;
            }
            assert!(room.step()?);
            if t != 12 {
                assert!(room.state.history.current().events.is_empty());
            }
            if supported && (2..=9).contains(&t) {
                let x = t as i32 + 3;
                assert_eq!(at(&room, x, 5), 24);
                if x < 12 {
                    assert_eq!(at(&room, x + 1, 5), 0);
                }
            }
            if t == 12 || t == 13 || (!supported && t > 13) {
                assert_eq!(at(&room, 8, 5), 0);
            }
            if supported && t == 14 {
                assert_eq!(at(&room, 8, 5), 24);
            }
            if old != at(&room, 13, 5) {
                flips.push(t);
            }
        }
        if supported {
            assert_eq!(flips, [10, 13, 19, 22, 25, 28, 31, 34]);
        } else {
            assert_eq!(flips, [10, 13]);
        }
    }
    Ok(())
}

#[test]
fn converging_signals_create_material_that_can_extend_the_growth_front() -> Result<()> {
    for second in [false, true] {
        let mut cells = [[0; 16]; 8];
        cells[2][4] = 40;
        cells[3][3] = 9;
        cells[4][3] = 23;
        if second {
            cells[3][5] = 24;
        }
        let mut room = bench(cells)?;
        assert!(room.step()?);
        assert_eq!(at(&room, 4, 3), if second { 40 } else { 24 });
        assert_eq!(at(&room, 4, 4), 0);
        assert_eq!(at(&room, 3, 4), 24);
        assert!(room.step()?);
        assert_eq!(at(&room, 4, 4), if second { 24 } else { 0 });
    }
    Ok(())
}

#[tokio::test]
async fn dense_landscapes_fit_the_budget_and_a_failed_step_can_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut rt = Runtime::growth(dir.path(), "budget", 8).await?;
    rt.apply_limits(limits())?;
    let room = &mut rt.room;
    let (width, height) = room.engine.world().dimensions();
    assert_eq!((width, height), (85, 55));
    let entities = room.engine.world().entities().count();
    for pattern in [&[0][..], &[40], &[24], &[24, 41], &[40, 0, 0, 24, 0, 0, 41]] {
        for y in 0..height {
            for x in 0..width {
                let i = (x + y * width) as usize;
                room.engine
                    .set_cell(Position { x, y }, pattern[i % pattern.len()])?;
            }
        }
        assert!(room.step()?);
        assert_eq!(room.engine.world().entities().count(), entities);
        assert_eq!(room.engine.world().cells().len(), 85 * 55);
        if pattern == [24, 41] {
            assert!(
                room.engine
                    .world()
                    .cells()
                    .iter()
                    .all(|s| *s == 0 || *s == 41)
            );
        }
    }
    let before = room.engine.world().snapshot();
    let tick = room.state.tick;
    let request = action(
        1,
        tick + 1,
        Action::Operate {
            code: 72,
            x: 38,
            y: 24,
        },
    );
    room.handle(MAKER, request)?;
    room.limits.max_work = 1;
    assert!(!room.step()?);
    assert_eq!(room.state.tick, tick);
    assert_eq!(room.engine.world().snapshot(), before);
    assert_eq!(inbox(room, MAKER)["plans"][0]["status"], "queued");
    room.limits = limits();
    assert!(room.step()?);
    assert_eq!(inbox(room, MAKER)["plans"][0]["status"], "settled");
    Ok(())
}

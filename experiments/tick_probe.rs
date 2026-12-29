//! 单机计算实验。仅计时状态变化和局部视图提取，独立于未来的引擎和数据库。
use std::hint::black_box;
use std::time::Instant;

const SIDE: usize = 100;
const R: usize = 2;
const STRIDE: usize = SIDE + 2 * R;
const EMPTY: u8 = 7;
const REST: u8 = 4;
const ACTIVE: u8 = 9;
const COOL: u8 = 2;
type Board = [u8; STRIDE * STRIDE];
type View = [[u8; 2 * R + 1]; 2 * R + 1];

fn index(x: usize, y: usize) -> usize {
    (y + R) * STRIDE + x + R
}

fn advance(before: &Board, after: &mut Board, threshold: u8) {
    for y in 0..SIDE {
        for i in index(0, y)..index(SIDE, y) {
            after[i] = match before[i] {
                ACTIVE => COOL,
                COOL => REST,
                REST => {
                    let count = u8::from(before[i - 1] == ACTIVE)
                        + u8::from(before[i + 1] == ACTIVE)
                        + u8::from(before[i - STRIDE] == ACTIVE)
                        + u8::from(before[i + STRIDE] == ACTIVE);
                    if count == threshold { ACTIVE } else { REST }
                }
                _ => EMPTY,
            };
        }
    }
}

fn observe(board: &Board, x: usize, y: usize, view: &mut View) {
    // 边界外填空白，保持窗口大小固定。
    for (dy, row) in view.iter_mut().enumerate() {
        let start = (y + dy) * STRIDE + x;
        let end = start + row.len();
        row.copy_from_slice(&board[start..end]);
    }
}

fn measure(agents: usize) {
    const WARMUP: usize = 200;
    const SAMPLES: usize = 2_000;
    let mut current = Box::new([EMPTY; STRIDE * STRIDE]);
    let mut next = current.clone();
    for y in 0..SIDE {
        for x in 0..SIDE {
            current[index(x, y)] = REST;
        }
    }
    let mut views = vec![[[EMPTY; 2 * R + 1]; 2 * R + 1]; agents];
    let mut samples = Vec::with_capacity(SAMPLES);
    let threshold = black_box(1);
    for t in 0..WARMUP + SAMPLES {
        let start = Instant::now();
        // 以固定步长分散采样点，每个模拟实体尝试激发所在格。
        let position = |id: usize| {
            let cell = (id * 137 + t * 31) % (SIDE * SIDE);
            (cell % SIDE, cell / SIDE)
        };
        for id in 0..agents {
            let (x, y) = position(id);
            let cell = &mut current[index(x, y)];
            if *cell == REST {
                *cell = ACTIVE;
            }
        }
        advance(&current, &mut next, threshold);
        std::mem::swap(&mut current, &mut next);
        for (id, view) in views.iter_mut().enumerate() {
            let (x, y) = position(id);
            observe(&current, x, y, view);
        }
        black_box((&current, &views));
        let elapsed = start.elapsed().as_secs_f64() * 1_000_000.0;
        if t >= WARMUP {
            samples.push(elapsed);
        }
    }
    samples.sort_unstable_by(f64::total_cmp);
    println!(
        "{agents} agents, median {:.1} us, p95 {:.1} us",
        samples[SAMPLES / 2],
        samples[SAMPLES * 95 / 100 - 1]
    );
}

fn main() {
    for agents in [32, 128, 300] {
        measure(agents);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_snapshot_different_threshold() {
        let mut src = [EMPTY; STRIDE * STRIDE];
        let mut dst = src;
        src[index(0, 0)..index(3, 0)].copy_from_slice(&[ACTIVE, REST, ACTIVE]);
        advance(&src, &mut dst, 1);
        assert_eq!(&dst[index(0, 0)..index(3, 0)], &[COOL, REST, COOL]);
        advance(&src, &mut dst, 2);
        assert_eq!(&dst[index(0, 0)..index(3, 0)], &[COOL, ACTIVE, COOL]);
    }

    #[test]
    fn propagation_stops_after_one_cell_per_step() {
        let mut src = [EMPTY; STRIDE * STRIDE];
        let mut dst = src;
        src[index(0, 0)..index(3, 0)].copy_from_slice(&[ACTIVE, REST, REST]);
        advance(&src, &mut dst, 1);
        assert_eq!(&dst[index(0, 0)..index(3, 0)], &[COOL, ACTIVE, REST]);
    }

    #[test]
    fn local_view_excludes_distant_cells_at_both_edges() {
        let mut board = [EMPTY; STRIDE * STRIDE];
        board[index(0, 0)] = ACTIVE;
        board[index(SIDE - 1, SIDE - 1)] = REST;
        let mut view = [[EMPTY; 2 * R + 1]; 2 * R + 1];
        observe(&board, 0, 0, &mut view);
        assert_eq!(view[R][R], ACTIVE);
        assert!(!view.iter().flatten().any(|s| *s == REST));
        observe(&board, SIDE - 1, SIDE - 1, &mut view);
        assert_eq!(view[R][R], REST);
        assert!(!view.iter().flatten().any(|s| *s == ACTIVE));
    }
}

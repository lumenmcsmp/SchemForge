//! Built-in repeatable 2D motifs for `tile` ops (spirals, meanders, fretwork, lattices…).
//! A motif is a square-ish grid of cells: `#` = line (main block), `.` = field (second block), `+` = accent (third block).

pub type Grid = Vec<Vec<u8>>;

pub const NAMES: &[(&str, &str)] = &[
    ("spiral", "square spiral hook; tiles into a running band of hooks (default size 9; odd sizes look best)"),
    ("spiral_round", "octagonal (corner-cut) spiral, softer old-civilization look"),
    ("meander", "classic Greek-key / meander band"),
    ("fret", "stepped fret / stair-step spiral (Andean, Mesoamerican)"),
    ("diamond", "diamond lattice with accent centres"),
    ("chevron", "zigzag chevron stripes"),
    ("wave", "running wave / water scroll"),
    ("concentric", "concentric squares with accent centre"),
    ("checker", "checkerboard"),
    ("brick", "running-bond brick courses (mortar lines)"),
    ("cross", "cross/plus lattice with accent centre"),
    ("step", "stepped pyramid/terrace silhouette repeated"),
];

fn blank(n: usize, m: usize) -> Grid {
    vec![vec![b'.'; n]; m]
}

/// Square spiral walked from the top-left going right, leaving a one-cell gap between turns.
fn spiral(n: usize) -> Grid {
    let mut g = blank(n, n);
    let n_i = n as i32;
    let inb = |x: i32, y: i32| x >= 0 && y >= 0 && x < n_i && y < n_i;
    let line = |g: &Grid, x: i32, y: i32| inb(x, y) && g[y as usize][x as usize] == b'#';
    let (mut x, mut y, mut dx, mut dy) = (0i32, 0i32, 1i32, 0i32);
    g[0][0] = b'#';
    loop {
        // step if the next cell exists and the one after it doesn't touch an earlier turn of the spiral
        let can = |g: &Grid, dx: i32, dy: i32| inb(x + dx, y + dy) && !line(g, x + 2 * dx, y + 2 * dy);
        if !can(&g, dx, dy) {
            (dx, dy) = (-dy, dx);
            if !can(&g, dx, dy) {
                break;
            }
        }
        x += dx;
        y += dy;
        g[y as usize][x as usize] = b'#';
    }
    g
}

fn from_rows(rows: &[&str]) -> Grid {
    rows.iter().map(|r| r.bytes().collect()).collect()
}

pub fn make(name: &str, size: usize) -> Option<Grid> {
    let name = name.trim().to_ascii_lowercase();
    let odd = |s: usize, d: usize| if s == 0 { d } else { s }.max(3);
    Some(match name.as_str() {
        "spiral" => spiral(odd(size, 9)),
        "spiral_round" => {
            let n = odd(size, 9);
            let mut g = spiral(n);
            // round the four outer corners of the outermost ring
            for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
                if n >= 7 && g[y][x] == b'#' && !(x == 0 && y == 0) {
                    g[y][x] = b'.';
                }
            }
            g
        }
        "meander" => from_rows(&[
            "##########", //
            "#........#",
            "#.######.#",
            "#.#....#.#",
            "#.#.##.#.#",
            "#.#.#..#.#",
            "#.#.####.#",
            "#.#......#",
            "#.########",
            "#.........",
        ]),
        "fret" => from_rows(&["########", "#......#", "#.####.#", "#.#..#.#", "#.#.##.#", "#.#....#", "#.######", "#......."]),
        "diamond" => {
            let n = odd(size, 8);
            let c = (n as f32 - 1.0) / 2.0;
            let mut g = blank(n, n);
            for y in 0..n {
                for x in 0..n {
                    let d = (x as f32 - c).abs() + (y as f32 - c).abs();
                    g[y][x] = if d < 0.6 { b'+' } else if (d - c).abs() < 0.6 { b'#' } else { b'.' };
                }
            }
            g
        }
        "chevron" => {
            let n = odd(size, 8);
            let mut g = blank(n, n);
            let q = (n / 2).max(2);
            for y in 0..n {
                for x in 0..n {
                    let tri = x.min(n - 1 - x);
                    if (y + tri) % q == 0 {
                        g[y][x] = b'#';
                    }
                }
            }
            g
        }
        "wave" => {
            let n = odd(size, 8);
            let mut g = blank(n, n);
            for x in 0..n {
                let a = (std::f32::consts::TAU * x as f32 / n as f32).sin();
                let y = ((n as f32 - 1.0) / 2.0 - a * (n as f32 / 4.0)).round() as usize;
                g[y.min(n - 1)][x] = b'#';
                let nx = (x + 1) % n;
                let a2 = (std::f32::consts::TAU * nx as f32 / n as f32).sin();
                let y2 = ((n as f32 - 1.0) / 2.0 - a2 * (n as f32 / 4.0)).round() as usize;
                let (lo, hi) = (y.min(y2), y.max(y2));
                for yy in lo..=hi.min(n - 1) {
                    g[yy][x] = b'#';
                }
            }
            g
        }
        "concentric" => {
            let n = odd(size, 9);
            let mut g = blank(n, n);
            for y in 0..n {
                for x in 0..n {
                    let l = x.min(y).min(n - 1 - x).min(n - 1 - y);
                    g[y][x] = if l == (n - 1) / 2 && n % 2 == 1 { b'+' } else if l % 2 == 0 { b'#' } else { b'.' };
                }
            }
            g
        }
        "checker" => {
            let n = if size == 0 { 2 } else { size.max(2) };
            (0..n).map(|y| (0..n).map(|x| if (x + y) % 2 == 0 { b'#' } else { b'.' }).collect()).collect()
        }
        "brick" => {
            let mut g = blank(8, 8);
            for y in 0..8 {
                for x in 0..8 {
                    if y % 4 == 3 || (x + (y / 4) * 4) % 8 == 7 {
                        g[y][x] = b'#';
                    }
                }
            }
            g
        }
        "cross" => {
            let n = odd(size, 7);
            let c = n / 2;
            let mut g = blank(n, n);
            for i in 0..n {
                if (c as i32 - i as i32).abs() <= 0 {
                    for k in 0..n {
                        g[c][k] = b'#';
                        g[k][c] = b'#';
                    }
                }
            }
            g[c][c] = b'+';
            g
        }
        "step" => from_rows(&["...##...", "..####..", ".######.", "########", "........"]),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_named_motifs_build_and_have_lines() {
        for (n, _) in NAMES {
            let g = make(n, 0).unwrap_or_else(|| panic!("{n}"));
            assert!(!g.is_empty() && g.iter().all(|r| r.len() == g[0].len()), "{n} ragged");
            assert!(g.iter().flatten().any(|c| *c == b'#'), "{n} empty");
        }
        assert!(make("nope", 0).is_none());
    }

    #[test]
    fn spiral_is_a_connected_path_with_gaps() {
        let g = make("spiral", 9).unwrap();
        let lines = g.iter().flatten().filter(|c| **c == b'#').count();
        assert!(lines > 30 && lines < 60, "lines {lines}");
        // top row is a full line, row 1 is mostly gap (one-cell spacing)
        assert!(g[0].iter().all(|c| *c == b'#'));
        assert!(g[1][1..8].iter().all(|c| *c == b'.'));
    }
}

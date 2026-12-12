//! Built-in repeatable 2D motifs for `tile` ops: spirals, meanders, fretwork, lattices, scales and glyphs from many
//! building traditions. A motif is a grid of cells: `#` = line (main block), `.` = field (second block), `+` = accent
//! (third block). Every motif tiles seamlessly in both directions unless noted (glyphs like `ankh` carry their own margin).

pub type Grid = Vec<Vec<u8>>;

/// (name, cultures / use, description). Cultures are free text, searched by `by_culture`.
pub const NAMES: &[(&str, &str, &str)] = &[
    ("spiral", "neolithic minoan greek celtic", "square spiral hook; tiles into a running band of hooks (size 9-15)"),
    ("spiral_round", "celtic polynesian neolithic", "spiral with rounded outer corners"),
    ("meander", "greek roman", "classic Greek key / meander band"),
    ("fret", "maya aztec zapotec andean", "stepped fret (greca)"),
    ("step", "maya aztec pueblo andean", "stepped pyramid / terrace silhouette"),
    ("step_zigzag", "maya aztec andean navajo", "stair-stepped zigzag band (xonecuilli)"),
    ("kan", "maya aztec", "kan cross: plus with square centre and corner dots"),
    ("chakana", "andean inca tiwanaku", "stepped cross / star (chakana)"),
    ("mat", "maya andean african", "woven basket-weave mat (petate)"),
    ("tablero", "teotihuacan maya aztec", "framed recessed panels (talud-tablero)"),
    ("diamond", "maya navajo egyptian moorish", "diamond lattice with accent centres"),
    ("chevron", "egyptian african maya", "zigzag / chevron stripes (water)"),
    ("wave", "greek egyptian polynesian", "running sine wave"),
    ("seigaiha", "japanese chinese", "concentric wave arcs (seigaiha)"),
    ("scale", "egyptian roman japanese", "overlapping fish scales / feathers"),
    ("shippo", "japanese chinese", "overlapping circles forming four-petal flowers (shippo)"),
    ("rosette", "greek mesopotamian roman", "circular rosette medallion with petals"),
    ("ankh", "egyptian", "ankh glyph with margin; repeat with gap or in rows"),
    ("star8", "moorish islamic persian", "eight-pointed star lattice (khatam)"),
    ("lattice", "moorish islamic chinese", "diagonal lattice with crossing accents"),
    ("plait", "celtic norse roman", "diagonal twill / plaited cord"),
    ("chain", "norse celtic roman", "interlocked ring chain band"),
    ("herringbone", "roman african", "herringbone / arrow weave"),
    ("kente", "african akan", "woven strip colour blocks"),
    ("tapa", "polynesian oceanic", "rows of triangles (tapa cloth)"),
    ("crenel", "mesopotamian medieval egyptian", "crenellation / merlon band"),
    ("concentric", "neolithic celtic maya", "concentric squares with accent centre"),
    ("checker", "roman universal", "checkerboard"),
    ("brick", "roman universal", "running-bond brick courses (lines = mortar)"),
    ("cross", "byzantine medieval", "cross / plus lattice with accent centre"),
];

pub fn by_culture(c: &str) -> Vec<&'static str> {
    let c = c.to_ascii_lowercase();
    NAMES.iter().filter(|(_, cult, _)| cult.split(' ').any(|w| w == c || c.contains(w) || w.contains(c.as_str()))).map(|(n, _, _)| *n).collect()
}

fn blank(w: usize, h: usize) -> Grid {
    vec![vec![b'.'; w]; h]
}

fn from_rows(rows: &[&str]) -> Grid {
    rows.iter().map(|r| r.bytes().collect()).collect()
}

fn build(w: usize, h: usize, f: impl Fn(i32, i32) -> u8) -> Grid {
    (0..h).map(|y| (0..w).map(|x| f(x as i32, y as i32)).collect()).collect()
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

fn wrap(v: i32, n: i32) -> i32 {
    v.rem_euclid(n)
}

/// Staggered disc lattice shared by `seigaiha` and `scale`: discs of radius `r` painted row by row so lower rows overlap
/// upper ones; `rings` selects which radii are drawn as lines.
fn discs(r: i32, outline_only: bool) -> Grid {
    let n = 2 * r;
    build(n as usize, n as usize, |x, y| {
        let mut out = b'.';
        for j in -1i32..=3 {
            for i in -2..=2 {
                let (cx, cy) = (i * n + (j.rem_euclid(2)) * r, j * r);
                let d = (((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32).sqrt();
                let ring = d.round() as i32;
                if ring <= r {
                    out = if outline_only {
                        if ring == r { b'#' } else { b'.' }
                    } else if (r - ring) % 2 == 0 && r - ring <= 4 && ring > 0 {
                        b'#'
                    } else {
                        b'.'
                    };
                }
            }
        }
        out
    })
}

pub fn make(name: &str, size: usize) -> Option<Grid> {
    let name = name.trim().to_ascii_lowercase();
    let sz = |d: usize, min: usize| if size == 0 { d } else { size.max(min) };
    Some(match name.as_str() {
        "spiral" => spiral(sz(9, 3)),
        "spiral_round" => {
            // Archimedean spiral boss: one line and one gap per turn, centred in the tile (use with `gap` or a field)
            let n = sz(13, 7) as i32;
            let c = (n - 1) as f32 / 2.0;
            let pitch = 3.0f32;
            build(n as usize, n as usize, |x, y| {
                let (dx, dy) = (x as f32 - c, y as f32 - c);
                let d = (dx * dx + dy * dy).sqrt();
                if d > c + 0.5 {
                    return b'.';
                }
                let th = dy.atan2(dx).rem_euclid(std::f32::consts::TAU);
                let v = ((d - pitch * th / std::f32::consts::TAU) / pitch).rem_euclid(1.0);
                if d < 0.8 || v < 0.45 { b'#' } else { b'.' }
            })
        }
        "meander" => from_rows(&["##########", "#........#", "#.######.#", "#.#....#.#", "#.#.##.#.#", "#.#.#..#.#", "#.#.####.#", "#.#......#", "#.########", "#........."]),
        "fret" => from_rows(&["########", "#......#", "#.####.#", "#.#..#.#", "#.#.##.#", "#.#....#", "#.######", "#......."]),
        "step" => from_rows(&["...##...", "..####..", ".######.", "########", "........"]),
        "step_zigzag" => {
            // 2-wide, 1-tall stair zigzag, 2 rows thick
            let tri = |u: i32| {
                let u = wrap(u, 8);
                if u <= 4 { u } else { 8 - u }
            };
            build(16, 7, |x, y| {
                let t = tri(x / 2);
                if y == t || y == t + 1 || (t == 0 && y == 0) { b'#' } else { b'.' }
            })
        }
        "kan" => {
            let n = sz(9, 7) as i32;
            let c = (n - 1) / 2;
            build(n as usize, n as usize, |x, y| {
                let (dx, dy) = ((x - c).abs(), (y - c).abs());
                if dx <= 1 && dy <= 1 { b'+' } else if dx <= 1 || dy <= 1 { b'#' } else if dx == c - 1 && dy == c - 1 { b'#' } else { b'.' }
            })
        }
        "chakana" => {
            let c = 5i32;
            let w = |t: i32| 5 - 2 * (t / 2);
            build(11, 11, |x, y| {
                let (dx, dy) = ((x - c).abs(), (y - c).abs());
                if dx == 0 && dy == 0 { return b'+'; }
                if dx <= w(dy) && dy <= w(dx) { b'#' } else { b'.' }
            })
        }
        "mat" => build(8, 8, |x, y| {
            let parity = (x / 4 + y / 4) % 2;
            if (parity == 0 && y % 2 == 0) || (parity == 1 && x % 2 == 0) { b'#' } else { b'.' }
        }),
        "tablero" => build(12, 8, |x, y| {
            if x == 0 || x == 11 || y == 0 || y == 7 { b'#' } else if (x == 2 || x == 9) && (y == 2 || y == 5) { b'+' } else { b'.' }
        }),
        "diamond" => {
            let n = sz(8, 4);
            let c = (n as f32 - 1.0) / 2.0;
            build(n, n, |x, y| {
                let d = (x as f32 - c).abs() + (y as f32 - c).abs();
                if d < 0.6 { b'+' } else if (d - c).abs() < 0.6 { b'#' } else { b'.' }
            })
        }
        "chevron" => {
            let n = sz(8, 4);
            let q = (n / 2).max(2);
            build(n, n, |x, y| {
                let tri = (x as usize).min(n - 1 - x as usize);
                if (y as usize + tri) % q == 0 { b'#' } else { b'.' }
            })
        }
        "wave" => {
            let n = sz(12, 6) as i32;
            let amp = (n as f32 / 4.0).max(1.5);
            let yv = |x: i32| ((n as f32 - 1.0) / 2.0 - amp * (std::f32::consts::TAU * wrap(x, n) as f32 / n as f32).sin()).round() as i32;
            build(n as usize, n as usize, |x, y| {
                let (a, b) = (yv(x), yv(x + 1));
                if y >= a.min(b) && y <= a.max(b) { b'#' } else { b'.' }
            })
        }
        "seigaiha" => discs(sz(8, 4) as i32, false),
        "scale" => discs(sz(4, 3) as i32, true),
        "shippo" => {
            let s = sz(12, 6) as i32;
            let r = s as f32 * 0.7071;
            build(s as usize, s as usize, |x, y| {
                for i in -1..=1 {
                    for j in -1..=1 {
                        for (ox, oy) in [(0.0, 0.0), (s as f32 / 2.0, s as f32 / 2.0)] {
                            let (cx, cy) = (i as f32 * s as f32 + ox, j as f32 * s as f32 + oy);
                            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                            if (d - r).abs() < 0.7 {
                                return b'#';
                            }
                        }
                    }
                }
                b'.'
            })
        }
        "rosette" => {
            let n = sz(9, 7) as i32;
            let c = (n - 1) / 2;
            build(n as usize, n as usize, |x, y| {
                let (dx, dy) = (x - c, y - c);
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if dx == 0 && dy == 0 { b'+' } else if d.round() as i32 == c || (d <= c as f32 - 1.0 && (dx == 0 || dy == 0 || dx.abs() == dy.abs())) { b'#' } else { b'.' }
            })
        }
        "ankh" => from_rows(&["...###...", "..#...#..", "..#...#..", "..#...#..", "...###...", "....#....", ".#######.", "....#....", "....#....", "....#....", "....#....", "........."]),
        "star8" => {
            let inu = |x: i32, y: i32| {
                let (dx, dy) = ((wrap(x, 12) as f32 - 5.5).abs(), (wrap(y, 12) as f32 - 5.5).abs());
                dx.max(dy) <= 3.5 || dx + dy <= 6.0
            };
            build(12, 12, |x, y| {
                let (dx, dy) = ((x as f32 - 5.5).abs(), (y as f32 - 5.5).abs());
                if dx <= 0.5 && dy <= 0.5 { return b'+'; }
                if inu(x, y) && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(a, b)| !inu(x + a, y + b)) { b'#' } else { b'.' }
            })
        }
        "lattice" => {
            let n = sz(6, 4) as i32;
            build(n as usize, n as usize, |x, y| {
                let (a, b) = (wrap(x + y, n) == 0, wrap(x - y, n) == 0);
                if a && b { b'+' } else if a || b { b'#' } else { b'.' }
            })
        }
        "plait" => from_rows(&["##..##..", ".##..##.", "..##..##", "#..##..#"]),
        "chain" => build(6, 8, |x, y| {
            for ci in -1..=1 {
                let (cx, cy) = (2.5 + 6.0 * ci as f32, 3.5);
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if (d - 3.4).abs() < 0.6 {
                    return b'#';
                }
            }
            b'.'
        }),
        "herringbone" => build(8, 4, |x, y| {
            let lx = x % 4;
            let l = if (x / 4) % 2 == 0 { lx } else { 3 - lx };
            if (l + y) % 4 == 0 { b'#' } else { b'.' }
        }),
        "kente" => build(12, 8, |x, y| {
            let col = match x % 12 { 0..=2 => b'#', 3 => b'.', 4..=6 => b'+', 7 => b'.', 8..=9 => b'#', _ => b'+' };
            if y < 4 { col } else { match col { b'#' => b'+', b'+' => b'#', c => c } }
        }),
        "tapa" => build(8, 8, |x, y| {
            let hw = y as f32 / 2.0;
            if (x as f32 - 3.5).abs() <= hw { b'#' } else { b'.' }
        }),
        "crenel" => from_rows(&["##..##..", "##..##..", "##..##..", "########", "########", "........"]),
        "concentric" => {
            let n = sz(9, 3);
            build(n, n, |x, y| {
                let (x, y) = (x as usize, y as usize);
                let l = x.min(y).min(n - 1 - x).min(n - 1 - y);
                if l == (n - 1) / 2 && n % 2 == 1 { b'+' } else if l % 2 == 0 { b'#' } else { b'.' }
            })
        }
        "checker" => {
            let n = if size == 0 { 2 } else { size.max(2) };
            build(n, n, |x, y| if (x + y) % 2 == 0 { b'#' } else { b'.' })
        }
        "brick" => build(8, 8, |x, y| if y % 4 == 3 || (x + (y / 4) * 4) % 8 == 7 { b'#' } else { b'.' }),
        "cross" => {
            let n = sz(7, 5);
            let c = n / 2;
            build(n, n, |x, y| {
                let (x, y) = (x as usize, y as usize);
                if x == c && y == c { b'+' } else if x == c || y == c { b'#' } else { b'.' }
            })
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_named_motifs_build_and_have_lines() {
        for (n, _, _) in NAMES {
            let g = make(n, 0).unwrap_or_else(|| panic!("{n}"));
            assert!(!g.is_empty() && g.iter().all(|r| r.len() == g[0].len()), "{n} ragged");
            assert!(g.iter().flatten().any(|c| *c == b'#'), "{n} empty");
            assert!(g.iter().flatten().any(|c| *c == b'.'), "{n} has no field");
        }
        assert!(make("nope", 0).is_none());
        assert!(by_culture("maya").contains(&"fret") && by_culture("japanese").contains(&"seigaiha"));
    }

    #[test]
    fn spiral_is_a_connected_path_with_gaps() {
        let g = make("spiral", 9).unwrap();
        let lines = g.iter().flatten().filter(|c| **c == b'#').count();
        assert!(lines > 30 && lines < 60, "lines {lines}");
        assert!(g[0].iter().all(|c| *c == b'#'));
        assert!(g[1][1..8].iter().all(|c| *c == b'.'));
    }
}

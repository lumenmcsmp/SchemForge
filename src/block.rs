//! Block-state string helpers: `minecraft:oak_stairs[facing=east,half=top]`.

use std::collections::BTreeMap;

/// Adds the `minecraft:` namespace to the id part when missing.
pub fn with_namespace(s: &str) -> String {
    let s = s.trim();
    let id_end = s.find('[').unwrap_or(s.len());
    if s[..id_end].contains(':') {
        s.to_string()
    } else {
        format!("minecraft:{s}")
    }
}

/// Block id without properties (namespace untouched).
pub fn base_id(s: &str) -> &str {
    s.split('[').next().unwrap_or(s).trim()
}

/// Splits into id and `(key, value)` properties.
pub fn split(s: &str) -> (&str, Vec<(&str, &str)>) {
    match s.find('[') {
        None => (s.trim(), Vec::new()),
        Some(i) => {
            let inner = s[i + 1..].trim_end().trim_end_matches(']');
            let props = inner
                .split(',')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.trim(), v.trim()))
                .filter(|(k, _)| !k.is_empty())
                .collect();
            (s[..i].trim(), props)
        }
    }
}

fn join(id: &str, props: &BTreeMap<String, String>) -> String {
    if props.is_empty() {
        return id.to_string();
    }
    let body: Vec<String> = props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{id}[{}]", body.join(","))
}

/// Merges `props` (`"a=1,b=2"`) into `state`, overriding existing keys. Output properties are sorted.
pub fn with_props(state: &str, props: &str) -> String {
    let (id, existing) = split(state);
    let mut merged: BTreeMap<String, String> =
        existing.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    for kv in props.split(',') {
        if let Some((k, v)) = kv.split_once('=') {
            if !k.trim().is_empty() {
                merged.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    join(id, &merged)
}

/// Canonical form used for deduplication: namespaced, sorted properties, leaves made persistent.
pub fn canonical(state: &str) -> String {
    let ns = with_namespace(state);
    let (id, props) = split(&ns);
    let mut map: BTreeMap<String, String> =
        props.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if id.ends_with("_leaves") && !map.contains_key("persistent") {
        map.insert("persistent".into(), "true".into());
    }
    join(id, &map)
}

pub fn is_air(state: &str) -> bool {
    matches!(base_id(state), "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air" | "air")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_and_props() {
        assert_eq!(with_namespace("stone"), "minecraft:stone");
        assert_eq!(with_namespace("oak_stairs[facing=east]"), "minecraft:oak_stairs[facing=east]");
        assert_eq!(
            with_props("minecraft:oak_stairs[half=top,facing=east]", "facing=north"),
            "minecraft:oak_stairs[facing=north,half=top]"
        );
        assert_eq!(canonical("oak_leaves"), "minecraft:oak_leaves[persistent=true]");
        assert!(is_air("cave_air") || is_air("minecraft:cave_air"));
    }
}

fn dir_index(v: &str) -> Option<usize> {
    ["north", "east", "south", "west"].iter().position(|d| *d == v)
}

/// Applies a mirror (x and/or z) and then `q` quarter turns (x,z) -> (-z,x) to a block state's directional properties.
pub fn transform_state(state: &str, q: u8, mx: bool, mz: bool) -> String {
    let (id, props) = split(state);
    if props.is_empty() {
        return state.to_string();
    }
    let map_dir = |i: usize| -> usize {
        let mut i = i;
        if mx && (i == 1 || i == 3) {
            i = 4 - i;
        }
        if mz && (i == 0 || i == 2) {
            i = 2 - i;
        }
        (i + q as usize) % 4
    };
    let names = ["north", "east", "south", "west"];
    let flip = mx ^ mz;
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in props {
        let (nk, nv): (String, String) = match k {
            "facing" | "orientation" => match dir_index(v) {
                Some(i) => (k.to_string(), names[map_dir(i)].to_string()),
                None => (k.to_string(), v.to_string()),
            },
            "north" | "east" | "south" | "west" => (names[map_dir(dir_index(k).unwrap())].to_string(), v.to_string()),
            "axis" if q % 2 == 1 => (k.to_string(), match v { "x" => "z".into(), "z" => "x".into(), o => o.to_string() }),
            "shape" if flip => (k.to_string(), v.replace("left", "\u{1}").replace("right", "left").replace("\u{1}", "right")),
            "hinge" | "type" if flip && (v == "left" || v == "right") => (k.to_string(), if v == "left" { "right".into() } else { "left".into() }),
            "rotation" => match v.parse::<i32>() {
                Ok(r) => {
                    let r = if mx { (16 - r).rem_euclid(16) } else { r };
                    let r = if mz { (8 - r).rem_euclid(16) } else { r };
                    (k.to_string(), ((r + 4 * q as i32).rem_euclid(16)).to_string())
                }
                Err(_) => (k.to_string(), v.to_string()),
            },
            _ => (k.to_string(), v.to_string()),
        };
        out.insert(nk, nv);
    }
    join(id, &out)
}

#[cfg(test)]
mod transform_tests {
    use super::*;

    #[test]
    fn mirrors_and_rotates_directions() {
        assert_eq!(transform_state("minecraft:oak_stairs[facing=east,half=bottom,shape=outer_left]", 0, true, false), "minecraft:oak_stairs[facing=west,half=bottom,shape=outer_right]");
        assert_eq!(transform_state("minecraft:oak_stairs[facing=east]", 1, false, false), "minecraft:oak_stairs[facing=south]");
        assert_eq!(transform_state("minecraft:oak_fence[north=true]", 1, false, false), "minecraft:oak_fence[east=true]");
        assert_eq!(transform_state("minecraft:oak_log[axis=x]", 1, false, false), "minecraft:oak_log[axis=z]");
        assert_eq!(transform_state("minecraft:stone", 3, true, true), "minecraft:stone");
    }
}

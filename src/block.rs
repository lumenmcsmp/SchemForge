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

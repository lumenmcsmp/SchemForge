//! Token / cost accounting.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Only known when the backend reports it (Claude Code does; the raw API does not).
    pub cost_usd: f64,
}

impl Usage {
    /// Parses an Anthropic `usage` object.
    pub fn from_json(v: &Value) -> Usage {
        let n = |k: &str| v[k].as_u64().unwrap_or(0);
        Usage {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
            cost_usd: 0.0,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Usage::default()
    }

    pub fn add(&mut self, o: Usage) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
        self.cost_usd += o.cost_usd;
    }

    pub fn since(&self, before: Usage) -> Usage {
        Usage {
            input: self.input - before.input,
            output: self.output - before.output,
            cache_read: self.cache_read - before.cache_read,
            cache_write: self.cache_write - before.cache_write,
            cost_usd: self.cost_usd - before.cost_usd,
        }
    }
}

fn k(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            return f.write_str("usage unavailable");
        }
        write!(f, "in {} · out {}", k(self.input + self.cache_read + self.cache_write), k(self.output))?;
        if self.cache_read + self.cache_write > 0 {
            write!(f, " (cache read {} / write {})", k(self.cache_read), k(self.cache_write))?;
        }
        if self.cost_usd > 0.0 {
            write!(f, " · ${:.4}", self.cost_usd)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_add_display() {
        let u = Usage::from_json(&serde_json::json!({"input_tokens": 10, "output_tokens": 2500,
            "cache_read_input_tokens": 1200, "cache_creation_input_tokens": 3}));
        let mut t = Usage::default();
        t.add(u);
        t.add(Usage { cost_usd: 0.05, ..u });
        assert_eq!(t.output, 5000);
        let s = t.to_string();
        assert!(s.contains("out 5,000") && s.contains("$0.0500"), "{s}");
        assert_eq!(t.since(u).output, 2500);
    }
}

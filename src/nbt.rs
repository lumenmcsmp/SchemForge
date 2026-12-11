//! Minimal big-endian NBT writer/reader (enough for Sponge .schem and Litematica files).

use std::io::{Read, Write};

use anyhow::{bail, Result};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};

#[derive(Debug, Clone, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Str(String),
    ByteArray(Vec<u8>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
    List(Vec<Tag>),
    Compound(Vec<(String, Tag)>),
}

pub fn compound(items: Vec<(&str, Tag)>) -> Tag {
    Tag::Compound(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

pub fn s(v: &str) -> Tag {
    Tag::Str(v.to_string())
}

impl Tag {
    fn id(&self) -> u8 {
        match self {
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::Str(_) => 8,
            Tag::ByteArray(_) => 7,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
            Tag::List(_) => 9,
            Tag::Compound(_) => 10,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        match self {
            Tag::Compound(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

fn write_str(out: &mut Vec<u8>, v: &str) {
    out.extend_from_slice(&(v.len() as u16).to_be_bytes());
    out.extend_from_slice(v.as_bytes());
}

fn write_payload(out: &mut Vec<u8>, tag: &Tag) {
    match tag {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Str(v) => write_str(out, v),
        Tag::ByteArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            out.extend_from_slice(v);
        }
        Tag::IntArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes()));
        }
        Tag::LongArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes()));
        }
        Tag::List(v) => {
            out.push(v.first().map_or(0, Tag::id));
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            v.iter().for_each(|t| write_payload(out, t));
        }
        Tag::Compound(items) => {
            for (k, t) in items {
                out.push(t.id());
                write_str(out, k);
                write_payload(out, t);
            }
            out.push(0);
        }
    }
}

/// Serialises a named root tag (uncompressed).
pub fn to_bytes(root_name: &str, root: &Tag) -> Vec<u8> {
    let mut out = Vec::new();
    out.push(root.id());
    write_str(&mut out, root_name);
    write_payload(&mut out, root);
    out
}

pub fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(bytes)?;
    Ok(enc.finish()?)
}

pub fn gunzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}

// ---- reader ------------------------------------------------------------------------------------

struct Cur<'a>(&'a [u8]);

impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            bail!("unexpected end of NBT data");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?))
    }
    fn string(&mut self) -> Result<String> {
        let n = u16::from_be_bytes(self.take(2)?.try_into()?) as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

fn read_payload(c: &mut Cur, id: u8) -> Result<Tag> {
    Ok(match id {
        1 => Tag::Byte(c.take(1)?[0] as i8),
        2 => Tag::Short(i16::from_be_bytes(c.take(2)?.try_into()?)),
        3 => Tag::Int(c.i32()?),
        4 => Tag::Long(i64::from_be_bytes(c.take(8)?.try_into()?)),
        5 => Tag::Float(f32::from_be_bytes(c.take(4)?.try_into()?)),
        6 => Tag::Double(f64::from_be_bytes(c.take(8)?.try_into()?)),
        8 => Tag::Str(c.string()?),
        7 => {
            let n = c.i32()? as usize;
            Tag::ByteArray(c.take(n)?.to_vec())
        }
        11 => {
            let n = c.i32()? as usize;
            Tag::IntArray((0..n).map(|_| c.i32()).collect::<Result<_>>()?)
        }
        12 => {
            let n = c.i32()? as usize;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(i64::from_be_bytes(c.take(8)?.try_into()?));
            }
            Tag::LongArray(v)
        }
        9 => {
            let t = c.take(1)?[0];
            let n = c.i32()? as usize;
            Tag::List((0..n).map(|_| read_payload(c, t)).collect::<Result<_>>()?)
        }
        10 => {
            let mut items = Vec::new();
            loop {
                let t = c.take(1)?[0];
                if t == 0 {
                    break;
                }
                let k = c.string()?;
                items.push((k, read_payload(c, t)?));
            }
            Tag::Compound(items)
        }
        other => bail!("unsupported NBT tag id {other}"),
    })
}

/// Parses an uncompressed named root tag.
pub fn from_bytes(bytes: &[u8]) -> Result<(String, Tag)> {
    let mut c = Cur(bytes);
    let id = c.take(1)?[0];
    let name = c.string()?;
    Ok((name, read_payload(&mut c, id)?))
}

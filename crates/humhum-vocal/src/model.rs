//! Read ONNX metadata without loading tensor payloads. Seed a private copy of
//! stochastic graphs, leaving the installed model and process-wide RNG alone.
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, Cursor, Read, Seek, SeekFrom},
    path::Path,
};
type Result<T> = io::Result<T>;
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid ONNX field")
}
fn varint(r: &mut impl Read, pos: &mut u64) -> Result<u64> {
    let mut n = 0;
    for i in (0..63).step_by(7) {
        let mut b = [0];
        r.read_exact(&mut b)?;
        *pos += 1;
        n |= u64::from(b[0] & 127) << i;
        if b[0] < 128 {
            return Ok(n);
        }
    }
    Err(bad())
}
fn encode(mut n: usize) -> Vec<u8> {
    let mut b = vec![];
    while n >= 128 {
        b.push((n as u8) | 128);
        n >>= 7
    }
    b.push(n as u8);
    b
}
#[derive(Clone, Copy)]
struct Field {
    key: u64,
    at: u64,
    start: u64,
    end: u64,
}
fn fields(r: &mut (impl Read + Seek), start: u64, end: u64, keys: &[u64]) -> Result<Vec<Field>> {
    let mut at = start;
    let mut out = vec![];
    r.seek(SeekFrom::Start(start))?;
    while at < end {
        let mut pos = at;
        let key = varint(r, &mut pos)?;
        let len = match key & 7 {
            0 => {
                varint(r, &mut pos)?;
                0
            }
            1 => 8,
            2 => varint(r, &mut pos)?,
            5 => 4,
            _ => return Err(bad()),
        };
        let next = pos.checked_add(len).filter(|n| *n <= end).ok_or_else(bad)?;
        if keys.contains(&key) {
            if out.len() > 100000 {
                return Err(bad());
            }
            out.push(Field {
                key,
                at,
                start: pos,
                end: next,
            });
        }
        if next < end {
            r.seek_relative(i64::try_from(len).map_err(|_| bad())?)?;
        }
        at = next;
    }
    Ok(out)
}
fn name(r: &mut (impl Read + Seek), f: Field, key: u64) -> Result<String> {
    let Some(x) = fields(r, f.start, f.end, &[key])?.first().copied() else {
        return Ok(String::new());
    };
    if x.end - x.start > 4096 {
        return Err(bad());
    }
    r.seek(SeekFrom::Start(x.start))?;
    let mut buf = vec![0; (x.end - x.start) as usize];
    r.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| bad())
}
#[derive(Default, Clone)]
pub struct Signature {
    pub inputs: HashSet<String>,
    pub outputs: Vec<String>,
    pub random: bool,
}
fn noise(s: &str) -> bool {
    matches!(
        s,
        "RandomNormalLike" | "RandomNormal" | "RandomUniformLike" | "RandomUniform"
    )
}
fn seedable(r: &mut (impl Read + Seek), node: Field) -> Result<bool> {
    if !noise(&name(r, node, 34)?) {
        return Ok(false);
    }
    for attr in fields(r, node.start, node.end, &[42])? {
        if name(r, attr, 10)? == "seed" {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn inspect(path: &Path) -> Result<Signature> {
    use std::sync::{LazyLock, Mutex};
    use std::{collections::HashMap, path::PathBuf, time::SystemTime};
    type Cache = HashMap<PathBuf, (SystemTime, u64, Signature)>;
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
    let meta = path.metadata()?;
    let stamp = meta.modified()?;
    if let Ok(cache) = CACHE.lock()
        && let Some((t, n, s)) = cache.get(path)
        && *t == stamp
        && *n == meta.len()
    {
        return Ok(s.clone());
    }
    let info = scan(path)?;
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() > 512 {
            cache.clear();
        }
        cache.insert(path.into(), (stamp, meta.len(), info.clone()));
    }
    Ok(info)
}
fn scan(path: &Path) -> Result<Signature> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut r = BufReader::with_capacity(65536, file);
    let graph = *fields(&mut r, 0, len, &[58])?.first().ok_or_else(bad)?;
    let mut info = Signature::default();
    for f in fields(&mut r, graph.start, graph.end, &[10, 90, 98])? {
        match f.key {
            90 => {
                info.inputs.insert(name(&mut r, f, 10)?);
            }
            98 => info.outputs.push(name(&mut r, f, 10)?),
            _ if !info.random => info.random = seedable(&mut r, f)?,
            _ => (),
        }
    }
    Ok(info)
}
pub fn seeded(path: &Path, seed: u32) -> Result<Option<Vec<u8>>> {
    if !inspect(path)?.random {
        return Ok(None);
    }
    let mut data = std::fs::read(path)?;
    let mut r = Cursor::new(data.as_slice());
    let graph = *fields(&mut r, 0, data.len() as u64, &[58])?
        .first()
        .ok_or_else(bad)?;
    let mut patches = Vec::new();
    for f in fields(&mut r, graph.start, graph.end, &[10])? {
        if !seedable(&mut r, f)? {
            continue;
        }
        let n = (seed.wrapping_add(patches.len() as u32 * 7919) % 16_777_215 + 1) as f32;
        // NodeProto.attribute = AttributeProto { name: seed, f: n, type: FLOAT }.
        let mut extra = vec![42, 14, 10, 4, 115, 101, 101, 100, 21];
        extra.extend(n.to_le_bytes());
        extra.extend([160, 1, 1]);
        patches.push((f, extra));
    }
    if patches.is_empty() {
        return Ok(None);
    }
    let mut size = (graph.end - graph.start) as usize;
    for (f, extra) in patches.into_iter().rev() {
        let replacement = encode((f.end - f.start) as usize + extra.len());
        size = (size + extra.len() + replacement.len())
            .checked_sub((f.start - f.at - 1) as usize)
            .ok_or_else(bad)?;
        data.splice(f.end as usize..f.end as usize, extra);
        data.splice((f.at + 1) as usize..f.start as usize, replacement);
    }
    data.splice((graph.at + 1) as usize..graph.start as usize, encode(size));
    Ok(Some(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stochastic_graph_is_seeded_only_in_memory() {
        let path =
            std::env::temp_dir().join(format!("humhum-test-seed-{}.onnx", std::process::id()));
        let mut graph = vec![58, 25, 10, 18, 34, 16];
        graph.extend(b"RandomNormalLike");
        graph.extend([90, 3, 10, 1, b'x']);
        std::fs::write(&path, &graph).unwrap();
        let info = scan(&path).unwrap();
        assert!(info.random && info.inputs.contains("x"));
        let copy = seeded(&path, 1).unwrap().unwrap();
        assert_ne!(copy, seeded(&path, 2).unwrap().unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), graph);
        std::fs::write(&path, &copy).unwrap();
        assert!(!scan(&path).unwrap().random);
        assert!(seeded(&path, 2).unwrap().is_none());
        std::fs::write(&path, &copy[..copy.len() - 1]).unwrap();
        assert!(scan(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}

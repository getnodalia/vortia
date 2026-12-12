//! Groups: the names an object holds and where each one leads.

use crate::cursor::Cur;
use crate::error::{Result, corrupt, unsupported};
use crate::object::{MSG_LINK, MSG_LINK_INFO, MSG_SYMBOL_TABLE, read_object};
use crate::{File, undefined};

const MAX_NODES: usize = 200_000;

/// The hard links of the group whose header is at `address`: name and object header address.
pub(crate) fn children(file: &File, address: u64) -> Result<Vec<(String, u64)>> {
    let messages = read_object(file, address)?;
    let o = file.offset_size();
    let mut out = Vec::new();
    for message in &messages {
        let mut cur = Cur::new(&message.data);
        match message.kind {
            MSG_SYMBOL_TABLE => {
                let tree = cur.uint(o)?;
                let heap = cur.uint(o)?;
                symbol_table(file, tree, heap, &mut out)?;
            }
            MSG_LINK => {
                if let Some(link) = link(file, &mut cur)? {
                    out.push(link);
                }
            }
            MSG_LINK_INFO => {
                cur.skip(1)?;
                let flags = cur.u8()?;
                if flags & 1 != 0 {
                    cur.skip(8)?;
                }
                let heap = cur.uint(o)?;
                if !undefined(heap, o) {
                    dense(file, heap, cur.uint(o)?, &mut out)?;
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// A link message; only hard links lead anywhere this reader follows.
fn link(file: &File, cur: &mut Cur) -> Result<Option<(String, u64)>> {
    if cur.u8()? != 1 {
        return corrupt("a link message version");
    }
    let flags = cur.u8()?;
    let kind = if flags & 0x08 != 0 { cur.u8()? } else { 0 };
    if flags & 0x04 != 0 {
        cur.skip(8)?;
    }
    if flags & 0x10 != 0 {
        cur.skip(1)?;
    }
    let len = cur.uint(1usize << (flags & 3))? as usize;
    let name = String::from_utf8_lossy(cur.take(len)?).into_owned();
    if kind == 0 {
        Ok(Some((name, cur.uint(file.offset_size())?)))
    } else {
        Ok(None)
    }
}

fn symbol_table(file: &File, tree: u64, heap: u64, out: &mut Vec<(String, u64)>) -> Result<()> {
    let (o, l) = (file.offset_size(), file.length_size());
    let head = file.read(heap, 8 + 2 * l + o)?;
    let mut cur = Cur::new(&head);
    if cur.take(4)? != b"HEAP" {
        return corrupt("a local heap");
    }
    cur.skip(4)?;
    let size = usize::try_from(cur.uint(l)?).or_else(|_| corrupt("a heap size"))?;
    cur.skip(l)?;
    let data = cur.uint(o)?;
    let names = file.read(data, size)?;

    let mut nodes = vec![tree];
    let mut seen = 0;
    while let Some(node) = nodes.pop() {
        seen += 1;
        if seen > MAX_NODES {
            return corrupt("too many nodes in a group");
        }
        let head = file.read(node, 8 + 2 * o)?;
        let mut cur = Cur::new(&head);
        if cur.take(4)? != b"TREE" {
            return corrupt("a group B-tree node");
        }
        let kind = cur.u8()?;
        let level = cur.u8()?;
        let used = cur.u16()? as usize;
        if kind != 0 {
            return corrupt("a chunk node inside a group");
        }
        // Keys and children alternate: key, child, key, child, ..., key.
        let body = file.read(node + 8 + 2 * o as u64, l + used * (l + o))?;
        let mut cur = Cur::new(&body);
        cur.skip(l)?;
        for _ in 0..used {
            let child = cur.uint(o)?;
            cur.skip(l)?;
            if level > 0 {
                nodes.push(child);
            } else {
                entries(file, child, &names, out)?;
            }
        }
    }
    Ok(())
}

/// The symbol table entries of one leaf node.
fn entries(file: &File, node: u64, names: &[u8], out: &mut Vec<(String, u64)>) -> Result<()> {
    let o = file.offset_size();
    let head = file.read(node, 8)?;
    let mut cur = Cur::new(&head);
    if cur.take(4)? != b"SNOD" {
        return corrupt("a symbol table node");
    }
    cur.skip(2)?;
    let count = cur.u16()? as usize;
    let each = 2 * o + 24;
    let body = file.read(node + 8, count.saturating_mul(each))?;
    let mut cur = Cur::new(&body);
    for _ in 0..count {
        let name_at = cur.uint(o)? as usize;
        let object = cur.uint(o)?;
        cur.skip(24)?;
        let rest = names.get(name_at..).unwrap_or_default();
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        let name = String::from_utf8_lossy(rest.get(..end).unwrap_or_default()).into_owned();
        out.push((name, object));
    }
    Ok(())
}

// Dense groups with a single name-index leaf and managed 7-byte heap IDs.
// Accept only unfiltered direct blocks or one row of equal-sized direct blocks.
fn dense(file: &File, heap: u64, tree: u64, out: &mut Vec<(String, u64)>) -> Result<()> {
    if file.offset_size() != 8 || file.length_size() != 8 {
        return unsupported("dense group address sizes");
    }
    let header = file.read(heap, 146)?;
    let mut h = Cur::new(&header);
    if h.take(10)? != b"FRHP\0\x07\0\0\0\x02" {
        return unsupported("dense heap parameters");
    }
    h.skip(100)?;
    let width = h.u16()? as usize;
    let size = h.uint(8)?;
    h.skip(8)?;
    if h.u16()? != 32 || width == 0 || width > 64 || !(21..=65536).contains(&size) {
        return unsupported("dense heap dimensions");
    }
    h.skip(2)?;
    let root = h.uint(8)?;
    let mut blocks = Vec::new();
    match h.u16()? {
        0 => blocks.push(root),
        1 => {
            let indirect = file.read(root, 17 + 8 * width)?;
            let mut i = Cur::new(&indirect);
            if i.take(5)? != b"FHIB\0" || i.uint(8)? != heap || i.uint(4)? != 0 {
                return corrupt("dense indirect block");
            }
            for _ in 0..width {
                blocks.push(i.uint(8)?);
            }
        }
        _ => return unsupported("multi-row dense heap"),
    }
    let head = file.read(tree, 38)?;
    let mut b = Cur::new(&head);
    if b.take(6)? != b"BTHD\0\x05" {
        return corrupt("dense name index");
    }
    let node = b.uint(4)?;
    if b.u16()? != 11 || b.u16()? != 0 {
        return unsupported("multi-level dense name index");
    }
    b.skip(2)?;
    let leaf = b.uint(8)?;
    let count = b.u16()? as usize;
    if count > 4096 || (count * 11 + 10) as u64 > node || b.uint(8)? != count as u64 {
        return corrupt("dense link count");
    }
    let data = file.read(leaf, 6 + count * 11)?;
    let mut records = Cur::new(&data);
    if records.take(6)? != b"BTLF\0\x05" {
        return corrupt("dense name leaf");
    }
    let mut cache = std::collections::BTreeMap::new();
    for _ in 0..count {
        records.skip(4)?;
        if records.u8()? != 0 {
            return unsupported("non-managed heap ID");
        }
        let offset = records.uint(4)?;
        let len = records.u16()? as usize;
        let key = offset / size;
        let start = (offset % size) as usize;
        let Some(&addr) = blocks.get(key as usize) else {
            return corrupt("dense block index");
        };
        if start < 21 || start + len > size as usize || len > 4096 {
            return corrupt("dense link bounds");
        }
        if let std::collections::btree_map::Entry::Vacant(e) = cache.entry(key) {
            let bytes = file.read(addr, size as usize)?;
            let mut block = Cur::new(&bytes);
            if block.take(5)? != b"FHDB\0" || block.uint(8)? != heap || block.uint(4)? != key * size
            {
                return corrupt("dense direct block");
            }
            e.insert(bytes);
        }
        let Some(bytes) = cache.get(&key).and_then(|v| v.get(start..start + len)) else {
            return corrupt("dense link");
        };
        if let Some(item) = link(file, &mut Cur::new(bytes))? {
            out.push(item);
        }
    }
    Ok(())
}

#[cfg(test)]
mod dense_tests {
    use super::*;
    #[test]
    fn managed_link_stays_in_its_direct_block() -> Result<()> {
        // Synthetic single-record index. A link crossing a block boundary must fail.
        let mut bytes = vec![0u8; 512];
        for (start, data) in [
            (0, &b"FRHP\0\x07\0\0\0\x02"[..]),
            (110, b"\x04\0\x40"),
            (128, b"\x20"),
            (132, b"\0\x01"),
            (150, b"BTHD\0\x05\0\x02\0\0\x0b"),
            (166, b"\xc8"),
            (174, b"\x01\0\x01"),
            (200, b"BTLF\0\x05"),
            (211, b"\x15\0\0\0\x0c"),
            (256, b"FHDB"),
            (277, b"\x01\0\x01x\x2a"),
        ] {
            if let Some(dst) = bytes.get_mut(start..start + data.len()) {
                dst.copy_from_slice(data);
            }
        }
        let file = |data| File {
            source: crate::Source::Memory(data),
            origin: 0,
            offset_size: 8,
            length_size: 8,
            root: 0,
        };
        let mut links = Vec::new();
        dense(&file(bytes.clone()), 0, 150, &mut links)?;
        assert_eq!(links, vec![("x".into(), 42)]);
        if let Some(offset) = bytes.get_mut(211) {
            *offset = 60;
        }
        assert!(dense(&file(bytes), 0, 150, &mut links).is_err());
        Ok(())
    }
}

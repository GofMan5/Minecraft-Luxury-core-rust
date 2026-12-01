//! port: net.minecraft.commands.arguments.NbtPathArgument @26.3

use lux_brigadier::exceptions::built_in_exceptions;
use lux_brigadier::{CommandSyntaxException, ImmutableStringReader, StringReader};
use lux_codec::snbt;
use lux_nbt::{CompoundTag, ListTag, Tag};

#[derive(Debug, Clone, PartialEq)]
pub enum PathNode {
    CompoundChild(String),
    MatchRootObject(CompoundTag),
    MatchElement(CompoundTag),
    IndexedElement(i32),
    AllElements,
    MatchObject { name: String, pattern: CompoundTag },
}

#[derive(Debug, Clone, PartialEq)]
pub struct NbtPath {
    pub raw: String,
    pub nodes: Vec<PathNode>,
}

impl NbtPath {
    pub fn parse(reader: &mut StringReader) -> Result<Self, CommandSyntaxException> {
        let start = reader.get_cursor();
        let mut nodes = Vec::new();
        let mut first = true;
        while reader.can_read() && reader.peek() != ' ' {
            let node = parse_node(reader, first)?;
            nodes.push(node);
            first = false;
            if reader.can_read() {
                let c = reader.peek();
                if c != ' ' && c != '[' && c != '{' {
                    if c == '.' {
                        reader.skip();
                        if !reader.can_read() {
                            return Err(built_in_exceptions()
                                .reader_expected_symbol()
                                .create_with_context(reader, "node"));
                        }
                    } else {
                        break;
                    }
                }
            }
        }
        if nodes.is_empty() {
            return Err(built_in_exceptions()
                .reader_expected_symbol()
                .create_with_context(reader, "nbt_path"));
        }
        let end = reader.get_cursor();
        Ok(Self {
            raw: reader.get_string()[start..end].to_string(),
            nodes,
        })
    }

    pub fn get(&self, root: &Tag) -> Vec<Tag> {
        let mut current = vec![root.clone()];
        for node in &self.nodes {
            let mut next = Vec::new();
            for t in &current {
                get_node(node, t, &mut next);
            }
            if next.is_empty() {
                return Vec::new();
            }
            current = next;
        }
        current
    }

    pub fn set(&self, root: &mut Tag, value: &Tag) -> Result<usize, String> {
        set_at_nodes(&self.nodes, root, value)
    }

    pub fn remove(&self, root: &mut Tag) -> usize {
        remove_at_nodes(&self.nodes, root)
    }

    pub fn insert(&self, index: i32, root: &mut Tag, items: &[Tag]) -> Result<usize, String> {
        let parents = if self.nodes.len() > 1 {
            // Walk to targets of full path (must be lists)
            self.nodes.clone()
        } else {
            self.nodes.clone()
        };
        insert_at_nodes(&parents, index, root, items)
    }
}

fn parse_node(reader: &mut StringReader, first: bool) -> Result<PathNode, CommandSyntaxException> {
    let ch = reader.peek();
    match ch {
        '{' => {
            if !first {
                return Err(built_in_exceptions()
                    .dispatcher_parse_exception()
                    .create_with_context(reader, "Unexpected '{'"));
            }
            let pat = read_snbt_compound(reader)?;
            Ok(PathNode::MatchRootObject(pat))
        }
        '[' => {
            reader.skip();
            if !reader.can_read() {
                return Err(built_in_exceptions()
                    .reader_expected_symbol()
                    .create_with_context(reader, "]"));
            }
            let next_ch = reader.peek();
            let node = if next_ch == '{' {
                let pat = read_snbt_compound(reader)?;
                reader.expect(']')?;
                PathNode::MatchElement(pat)
            } else if next_ch == ']' {
                reader.skip();
                PathNode::AllElements
            } else {
                let idx = reader.read_int()?;
                reader.expect(']')?;
                PathNode::IndexedElement(idx)
            };
            Ok(node)
        }
        '"' | '\'' => {
            let name = reader.read_string()?;
            parse_maybe_match_object(reader, name)
        }
        _ => {
            let name = read_unquoted_name(reader)?;
            parse_maybe_match_object(reader, name)
        }
    }
}

fn parse_maybe_match_object(
    reader: &mut StringReader,
    name: String,
) -> Result<PathNode, CommandSyntaxException> {
    if reader.can_read() && reader.peek() == '{' {
        let pat = read_snbt_compound(reader)?;
        Ok(PathNode::MatchObject { name, pattern: pat })
    } else {
        Ok(PathNode::CompoundChild(name))
    }
}

fn read_unquoted_name(reader: &mut StringReader) -> Result<String, CommandSyntaxException> {
    let start = reader.get_cursor();
    while reader.can_read() && is_allowed_in_unquoted_name(reader.peek()) {
        reader.skip();
    }
    let end = reader.get_cursor();
    if start == end {
        return Err(built_in_exceptions()
            .reader_expected_symbol()
            .create_with_context(reader, "name"));
    }
    Ok(reader.get_string()[start..end].to_string())
}

fn is_allowed_in_unquoted_name(c: char) -> bool {
    c != ' ' && c != '"' && c != '\'' && c != '[' && c != ']' && c != '.' && c != '{' && c != '}'
}

pub fn read_snbt_compound(
    reader: &mut StringReader,
) -> Result<CompoundTag, CommandSyntaxException> {
    let start = reader.get_cursor();
    let rest = &reader.get_string()[start..];
    let mut depth = 0i32;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    let mut end_rel = None;
    for (idx, ch) in rest.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_quote = Some(ch),
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end_rel = Some(idx + ch.len_utf8());
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end_len) = end_rel else {
        return Err(built_in_exceptions()
            .reader_expected_symbol()
            .create_with_context(reader, "}"));
    };
    let slice = &rest[..end_len];
    let comp = snbt::parse_compound(slice).map_err(|e| {
        built_in_exceptions()
            .dispatcher_parse_exception()
            .create_with_context(reader, &e.to_string())
    })?;
    reader.set_cursor(start + end_len);
    Ok(comp)
}

pub fn compare_nbt(pattern: &Tag, target: &Tag, compare_list_items: bool) -> bool {
    if pattern == target {
        return true;
    }
    match (pattern, target) {
        (Tag::Compound(p), Tag::Compound(t)) => {
            for (k, pv) in p {
                let Some(tv) = k.as_str().and_then(|ks| t.get(ks)) else {
                    return false;
                };
                if !compare_nbt(pv, tv, compare_list_items) {
                    return false;
                }
            }
            true
        }
        (Tag::List(p), Tag::List(t)) if compare_list_items => {
            if p.0.is_empty() {
                return t.0.is_empty();
            }
            p.0.iter()
                .all(|pi| t.0.iter().any(|ti| compare_nbt(pi, ti, compare_list_items)))
        }
        _ => false,
    }
}

pub fn merge_compound(dst: &mut CompoundTag, src: &CompoundTag) {
    for (k, v) in src {
        if let (Some(ks), Tag::Compound(incoming)) = (k.as_str(), v)
            && let Some(Tag::Compound(existing)) = dst.get_mut(ks)
        {
            merge_compound(existing, incoming);
        } else {
            dst.insert(k.clone(), v.clone());
        }
    }
}

fn get_node(node: &PathNode, tag: &Tag, out: &mut Vec<Tag>) {
    match node {
        PathNode::CompoundChild(name) => {
            if let Tag::Compound(c) = tag
                && let Some(v) = c.get(name)
            {
                out.push(v.clone());
            }
        }
        PathNode::MatchRootObject(pat) => {
            if matches!(tag, Tag::Compound(_))
                && compare_nbt(&Tag::Compound(pat.clone()), tag, true)
            {
                out.push(tag.clone());
            }
        }
        PathNode::MatchObject { name, pattern } => {
            if let Tag::Compound(c) = tag
                && let Some(v @ Tag::Compound(_)) = c.get(name)
                && compare_nbt(&Tag::Compound(pattern.clone()), v, true)
            {
                out.push(v.clone());
            }
        }
        PathNode::IndexedElement(idx) => {
            let len = collection_len(tag);
            let actual = if *idx < 0 { len + *idx } else { *idx };
            if actual >= 0
                && (actual as usize) < (len as usize)
                && let Some(el) = collection_get(tag, actual as usize)
            {
                out.push(el);
            }
        }
        PathNode::AllElements => {
            collection_extend(tag, out);
        }
        PathNode::MatchElement(pat) => {
            if let Tag::List(l) = tag {
                for el in &l.0 {
                    if matches!(el, Tag::Compound(_))
                        && compare_nbt(&Tag::Compound(pat.clone()), el, true)
                    {
                        out.push(el.clone());
                    }
                }
            }
        }
    }
}

fn set_at_nodes(nodes: &[PathNode], tag: &mut Tag, value: &Tag) -> Result<usize, String> {
    if nodes.is_empty() {
        return Ok(0);
    }
    if nodes.len() == 1 {
        return set_leaf(&nodes[0], tag, value);
    }
    let head = &nodes[0];
    let rest = &nodes[1..];
    let mut changed = 0usize;
    match head {
        PathNode::CompoundChild(name) => {
            if let Tag::Compound(c) = tag {
                if !c.contains_key(name) {
                    let placeholder = default_container_for(&rest[0]);
                    c.insert(name.as_str(), placeholder);
                }
                if let Some(child) = c.get_mut(name) {
                    changed += set_at_nodes(rest, child, value)?;
                }
            }
        }
        PathNode::MatchRootObject(pat) => {
            if matches!(tag, Tag::Compound(_))
                && compare_nbt(&Tag::Compound(pat.clone()), tag, true)
            {
                changed += set_at_nodes(rest, tag, value)?;
            }
        }
        PathNode::MatchObject { name, pattern } => {
            if let Tag::Compound(c) = tag
                && let Some(child) = c.get_mut(name)
                && compare_nbt(&Tag::Compound(pattern.clone()), child, true)
            {
                changed += set_at_nodes(rest, child, value)?;
            }
        }
        PathNode::IndexedElement(idx) => {
            if let Tag::List(l) = tag {
                let len = l.0.len() as i32;
                let actual = if *idx < 0 { len + *idx } else { *idx };
                if actual >= 0 && (actual as usize) < l.0.len() {
                    changed += set_at_nodes(rest, &mut l.0[actual as usize], value)?;
                }
            }
        }
        PathNode::AllElements => {
            if let Tag::List(l) = tag {
                for el in &mut l.0 {
                    changed += set_at_nodes(rest, el, value)?;
                }
            }
        }
        PathNode::MatchElement(pat) => {
            if let Tag::List(l) = tag {
                for el in &mut l.0 {
                    if compare_nbt(&Tag::Compound(pat.clone()), el, true) {
                        changed += set_at_nodes(rest, el, value)?;
                    }
                }
            }
        }
    }
    Ok(changed)
}

fn set_leaf(node: &PathNode, tag: &mut Tag, value: &Tag) -> Result<usize, String> {
    match node {
        PathNode::CompoundChild(name) => {
            if let Tag::Compound(c) = tag {
                let changed = usize::from(c.get(name) != Some(value));
                c.insert(name.as_str(), value.clone());
                return Ok(changed);
            }
            Ok(0)
        }
        PathNode::MatchRootObject(pat) => {
            if matches!(tag, Tag::Compound(_))
                && compare_nbt(&Tag::Compound(pat.clone()), tag, true)
                && tag != value
            {
                *tag = value.clone();
                return Ok(1);
            }
            Ok(0)
        }
        PathNode::MatchObject { name, pattern } => {
            if let Tag::Compound(c) = tag
                && let Some(cur) = c.get_mut(name)
                && compare_nbt(&Tag::Compound(pattern.clone()), cur, true)
                && cur != value
            {
                *cur = value.clone();
                return Ok(1);
            }
            Ok(0)
        }
        PathNode::IndexedElement(idx) => {
            if let Tag::List(l) = tag {
                let len = l.0.len() as i32;
                let actual = if *idx < 0 { len + *idx } else { *idx };
                if actual >= 0 && (actual as usize) < l.0.len() {
                    let i = actual as usize;
                    if &l.0[i] != value {
                        l.0[i] = value.clone();
                        return Ok(1);
                    }
                }
            }
            Ok(0)
        }
        PathNode::AllElements => {
            if let Tag::List(l) = tag {
                let mut changed = 0;
                for el in &mut l.0 {
                    if el != value {
                        *el = value.clone();
                        changed += 1;
                    }
                }
                return Ok(changed);
            }
            Ok(0)
        }
        PathNode::MatchElement(pat) => {
            if let Tag::List(l) = tag {
                let mut changed = 0;
                for el in &mut l.0 {
                    if compare_nbt(&Tag::Compound(pat.clone()), el, true) && el != value {
                        *el = value.clone();
                        changed += 1;
                    }
                }
                return Ok(changed);
            }
            Ok(0)
        }
    }
}

fn insert_at_nodes(
    nodes: &[PathNode],
    index: i32,
    tag: &mut Tag,
    items: &[Tag],
) -> Result<usize, String> {
    if nodes.is_empty() {
        if let Tag::List(l) = tag {
            let len = l.0.len() as i32;
            let actual = if index < 0 { len + index + 1 } else { index }.clamp(0, len) as usize;
            for (off, it) in items.iter().enumerate() {
                l.0.insert(actual + off, it.clone());
            }
            return Ok(items.len());
        }
        return Err("Expected list for insert".to_string());
    }
    let head = &nodes[0];
    let rest = &nodes[1..];
    match head {
        PathNode::CompoundChild(name) => {
            if let Tag::Compound(c) = tag {
                if !c.contains_key(name) && rest.is_empty() {
                    c.insert(name.as_str(), Tag::List(ListTag::new()));
                }
                if let Some(child) = c.get_mut(name) {
                    return insert_at_nodes(rest, index, child, items);
                }
            }
            Ok(0)
        }
        PathNode::MatchRootObject(pat) => {
            if compare_nbt(&Tag::Compound(pat.clone()), tag, true) {
                insert_at_nodes(rest, index, tag, items)
            } else {
                Ok(0)
            }
        }
        PathNode::IndexedElement(idx) => {
            if let Tag::List(l) = tag {
                let len = l.0.len() as i32;
                let actual = if *idx < 0 { len + *idx } else { *idx };
                if actual >= 0 && (actual as usize) < l.0.len() {
                    return insert_at_nodes(rest, index, &mut l.0[actual as usize], items);
                }
            }
            Ok(0)
        }
        PathNode::AllElements => {
            let mut total = 0;
            if let Tag::List(l) = tag {
                for el in &mut l.0 {
                    total += insert_at_nodes(rest, index, el, items)?;
                }
            }
            Ok(total)
        }
        PathNode::MatchElement(pat) => {
            let mut total = 0;
            if let Tag::List(l) = tag {
                for el in &mut l.0 {
                    if compare_nbt(&Tag::Compound(pat.clone()), el, true) {
                        total += insert_at_nodes(rest, index, el, items)?;
                    }
                }
            }
            Ok(total)
        }
        PathNode::MatchObject { name, pattern } => {
            if let Tag::Compound(c) = tag
                && let Some(child) = c.get_mut(name)
                && compare_nbt(&Tag::Compound(pattern.clone()), child, true)
            {
                return insert_at_nodes(rest, index, child, items);
            }
            Ok(0)
        }
    }
}

fn remove_at_nodes(nodes: &[PathNode], tag: &mut Tag) -> usize {
    if nodes.is_empty() {
        return 0;
    }
    if nodes.len() == 1 {
        return remove_leaf(&nodes[0], tag);
    }
    let head = &nodes[0];
    let rest = &nodes[1..];
    let mut removed = 0;
    match head {
        PathNode::CompoundChild(name) => {
            if let Tag::Compound(c) = tag
                && let Some(child) = c.get_mut(name)
            {
                removed += remove_at_nodes(rest, child);
            }
        }
        PathNode::MatchRootObject(pat) => {
            if compare_nbt(&Tag::Compound(pat.clone()), tag, true) {
                removed += remove_at_nodes(rest, tag);
            }
        }
        PathNode::MatchObject { name, pattern } => {
            if let Tag::Compound(c) = tag
                && let Some(child) = c.get_mut(name)
                && compare_nbt(&Tag::Compound(pattern.clone()), child, true)
            {
                removed += remove_at_nodes(rest, child);
            }
        }
        PathNode::IndexedElement(idx) => {
            if let Tag::List(l) = tag {
                let len = l.0.len() as i32;
                let actual = if *idx < 0 { len + *idx } else { *idx };
                if actual >= 0 && (actual as usize) < l.0.len() {
                    removed += remove_at_nodes(rest, &mut l.0[actual as usize]);
                }
            }
        }
        PathNode::AllElements => {
            if let Tag::List(l) = tag {
                for el in &mut l.0 {
                    removed += remove_at_nodes(rest, el);
                }
            }
        }
        PathNode::MatchElement(pat) => {
            if let Tag::List(l) = tag {
                for el in &mut l.0 {
                    if compare_nbt(&Tag::Compound(pat.clone()), el, true) {
                        removed += remove_at_nodes(rest, el);
                    }
                }
            }
        }
    }
    removed
}

fn remove_leaf(node: &PathNode, tag: &mut Tag) -> usize {
    match node {
        PathNode::CompoundChild(name) => {
            if let Tag::Compound(c) = tag {
                usize::from(c.remove(name).is_some())
            } else {
                0
            }
        }
        PathNode::IndexedElement(idx) => {
            if let Tag::List(l) = tag {
                let len = l.0.len() as i32;
                let actual = if *idx < 0 { len + *idx } else { *idx };
                if actual >= 0 && (actual as usize) < l.0.len() {
                    l.0.remove(actual as usize);
                    return 1;
                }
            }
            0
        }
        PathNode::AllElements => {
            if let Tag::List(l) = tag {
                let n = l.0.len();
                l.0.clear();
                n
            } else {
                0
            }
        }
        PathNode::MatchElement(pat) => {
            if let Tag::List(l) = tag {
                let before = l.0.len();
                let pat_tag = Tag::Compound(pat.clone());
                l.0.retain(|el| !compare_nbt(&pat_tag, el, true));
                before - l.0.len()
            } else {
                0
            }
        }
        PathNode::MatchObject { name, pattern } => {
            if let Tag::Compound(c) = tag
                && let Some(cur) = c.get(name)
                && compare_nbt(&Tag::Compound(pattern.clone()), cur, true)
            {
                c.remove(name);
                return 1;
            }
            0
        }
        PathNode::MatchRootObject(_) => 0,
    }
}

fn default_container_for(next: &PathNode) -> Tag {
    match next {
        PathNode::IndexedElement(_) | PathNode::AllElements | PathNode::MatchElement(_) => {
            Tag::List(ListTag::new())
        }
        _ => Tag::Compound(CompoundTag::new()),
    }
}

fn collection_len(tag: &Tag) -> i32 {
    match tag {
        Tag::List(l) => l.0.len() as i32,
        Tag::ByteArray(b) => b.len() as i32,
        Tag::IntArray(a) => a.len() as i32,
        Tag::LongArray(a) => a.len() as i32,
        _ => 0,
    }
}

fn collection_get(tag: &Tag, i: usize) -> Option<Tag> {
    match tag {
        Tag::List(l) => l.0.get(i).cloned(),
        Tag::ByteArray(b) => b.get(i).copied().map(Tag::Byte),
        Tag::IntArray(a) => a.get(i).copied().map(Tag::Int),
        Tag::LongArray(a) => a.get(i).copied().map(Tag::Long),
        _ => None,
    }
}

fn collection_extend(tag: &Tag, out: &mut Vec<Tag>) {
    match tag {
        Tag::List(l) => out.extend(l.0.iter().cloned()),
        Tag::ByteArray(b) => out.extend(b.iter().copied().map(Tag::Byte)),
        Tag::IntArray(a) => out.extend(a.iter().copied().map(Tag::Int)),
        Tag::LongArray(a) => out.extend(a.iter().copied().map(Tag::Long)),
        _ => {}
    }
}

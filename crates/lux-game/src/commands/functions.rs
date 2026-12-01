//! port: net.minecraft.server.ServerFunctionManager @26.3

use std::collections::{BTreeMap, BinaryHeap};
use std::sync::{Arc, Mutex, RwLock};

use indexmap::IndexMap;
use lux_core::Identifier;
use lux_nbt::{CompoundTag, Tag};

#[derive(Debug, Clone)]
pub enum FunctionLine {
    Command(String),
    MacroTemplate(Vec<MacroPart>),
}

#[derive(Debug, Clone)]
pub enum MacroPart {
    Literal(String),
    Var(String),
}

#[derive(Debug, Clone)]
pub struct CommandFunction {
    pub id: Identifier,
    pub lines: Vec<FunctionLine>,
    pub has_macros: bool,
}

impl CommandFunction {
    pub fn compile(id: Identifier, raw: &str) -> Result<Self, String> {
        let joined = join_continuations(raw);
        let mut lines = Vec::new();
        let mut has_macros = false;
        for line in joined {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(mac) = trimmed.strip_prefix('$') {
                has_macros = true;
                let parts = parse_macro_template(mac)?;
                lines.push(FunctionLine::MacroTemplate(parts));
            } else {
                let cmd = trimmed.strip_prefix('/').unwrap_or(trimmed).to_string();
                lines.push(FunctionLine::Command(cmd));
            }
        }
        Ok(Self {
            id,
            lines,
            has_macros,
        })
    }

    pub fn instantiate(&self, args: Option<&CompoundTag>) -> Result<Vec<String>, String> {
        let mut out = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            match line {
                FunctionLine::Command(c) => out.push(c.clone()),
                FunctionLine::MacroTemplate(parts) => {
                    let Some(map) = args else {
                        return Err(format!(
                            "Macro function '{}' called without arguments",
                            self.id
                        ));
                    };
                    let mut buf = String::new();
                    for part in parts {
                        match part {
                            MacroPart::Literal(s) => buf.push_str(s),
                            MacroPart::Var(k) => {
                                let val = map.get(k).ok_or_else(|| {
                                    format!(
                                        "Missing macro argument '{k}' in function '{}'",
                                        self.id
                                    )
                                })?;
                                buf.push_str(&stringify_macro_tag(val));
                            }
                        }
                    }
                    let cmd = buf.strip_prefix('/').unwrap_or(&buf).to_string();
                    out.push(cmd);
                }
            }
        }
        Ok(out)
    }
}

fn join_continuations(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut cur = String::new();
    let mut continuing = false;
    for raw_line in raw.lines() {
        let trimmed_start = raw_line.trim_start();
        if !continuing && (trimmed_start.trim_end().is_empty() || trimmed_start.starts_with('#')) {
            continue;
        }
        let no_trailing = trimmed_start.trim_end();
        if let Some(before_bs) = no_trailing.strip_suffix('\\') {
            cur.push_str(before_bs);
            continuing = true;
        } else {
            cur.push_str(no_trailing);
            result.push(std::mem::take(&mut cur));
            continuing = false;
        }
    }
    if continuing && !cur.is_empty() {
        result.push(cur);
    }
    result
}

fn parse_macro_template(s: &str) -> Result<Vec<MacroPart>, String> {
    let mut parts = Vec::new();
    let mut pos = 0usize;
    let bytes = s.as_bytes();
    let mut lit_start = 0usize;
    while pos < bytes.len() {
        if pos + 1 < bytes.len() && bytes[pos] == b'$' && bytes[pos + 1] == b'(' {
            if pos > lit_start {
                parts.push(MacroPart::Literal(s[lit_start..pos].to_string()));
            }
            let close = s[pos + 2..]
                .find(')')
                .ok_or_else(|| "Unclosed macro variable '$('".to_string())?;
            let var_name = &s[pos + 2..pos + 2 + close];
            if var_name.is_empty() {
                return Err("Empty macro variable '$()'".to_string());
            }
            parts.push(MacroPart::Var(var_name.to_string()));
            pos = pos + 2 + close + 1;
            lit_start = pos;
        } else {
            pos += 1;
        }
    }
    if lit_start < s.len() {
        parts.push(MacroPart::Literal(s[lit_start..].to_string()));
    }
    Ok(parts)
}

fn stringify_macro_tag(tag: &Tag) -> String {
    match tag {
        Tag::String(s) => s.to_string(),
        Tag::Byte(b) => b.to_string(),
        Tag::Short(s) => s.to_string(),
        Tag::Int(i) => i.to_string(),
        Tag::Long(l) => l.to_string(),
        Tag::Float(f) => f.to_string(),
        Tag::Double(d) => d.to_string(),
        other => lux_codec::snbt::format(other),
    }
}

#[derive(Debug, Default)]
pub struct FunctionLibrary {
    pub functions: IndexMap<String, Arc<CommandFunction>>,
    pub tags: IndexMap<String, Vec<Identifier>>,
}

impl FunctionLibrary {
    pub fn register_function(&mut self, func: CommandFunction) {
        self.functions.insert(func.id.to_string(), Arc::new(func));
    }

    pub fn add_to_tag(&mut self, tag_id: &Identifier, fn_id: Identifier) {
        let list = self.tags.entry(tag_id.to_string()).or_default();
        if !list.contains(&fn_id) {
            list.push(fn_id);
        }
    }

    pub fn clear_tag(&mut self, tag_id: &Identifier) {
        self.tags.shift_remove(&tag_id.to_string());
    }

    pub fn get_function(&self, id: &Identifier) -> Option<Arc<CommandFunction>> {
        self.functions.get(&id.to_string()).cloned()
    }

    pub fn get_tag(&self, id: &Identifier) -> Vec<Arc<CommandFunction>> {
        self.tags
            .get(&id.to_string())
            .map(|ids| {
                ids.iter()
                    .filter_map(|fid| self.functions.get(&fid.to_string()).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn function_ids(&self) -> Vec<String> {
        self.functions.keys().cloned().collect()
    }

    pub fn tag_ids(&self) -> Vec<String> {
        self.tags.keys().cloned().collect()
    }

    pub fn from_packs(packs: &[&crate::server::packs::pack_repository::LoadedPack]) -> Self {
        let mut lib = Self::default();
        for pack in packs {
            if let Ok(files) = pack.list_resources_with_ext("function", "mcfunction") {
                for (ns, rel, bytes) in files {
                    if let Ok(text) = std::str::from_utf8(&bytes) {
                        let path = rel.strip_suffix(".mcfunction").unwrap_or(&rel);
                        if let Ok(id) = Identifier::from_namespace_and_path(&ns, path)
                            && let Ok(func) = CommandFunction::compile(id, text)
                        {
                            lib.register_function(func);
                        }
                    }
                }
            }
            if let Ok(tag_files) = pack.list_json_resources("tags/function") {
                for (ns, rel, bytes) in tag_files {
                    let path = rel.strip_suffix(".json").unwrap_or(&rel);
                    let Ok(tag_id) = Identifier::from_namespace_and_path(&ns, path) else {
                        continue;
                    };
                    let Ok(text) = std::str::from_utf8(&bytes) else {
                        continue;
                    };
                    let Ok(val) = lux_codec::lenient_json::parse_str(text) else {
                        continue;
                    };
                    if val.get("replace").and_then(|v| v.as_bool()) == Some(true) {
                        lib.clear_tag(&tag_id);
                    }
                    if let Some(arr) = val.get("values").and_then(|v| v.as_array()) {
                        for entry in arr {
                            let s_opt = entry
                                .as_str()
                                .or_else(|| entry.get("id").and_then(|x| x.as_str()));
                            if let Some(raw_id) = s_opt {
                                let norm = if raw_id.contains(':') {
                                    raw_id.to_string()
                                } else {
                                    format!("minecraft:{raw_id}")
                                };
                                if let Ok(fn_id) = Identifier::parse(&norm) {
                                    lib.add_to_tag(&tag_id, fn_id);
                                }
                            }
                        }
                    }
                }
            }
        }
        lib
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ScheduledFunctionEvent {
    pub trigger_tick: u64,
    pub sub_order: u64,
    pub target: String,
    pub is_tag: bool,
}

impl Ord for ScheduledFunctionEvent {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .trigger_tick
            .cmp(&self.trigger_tick)
            .then_with(|| other.sub_order.cmp(&self.sub_order))
    }
}

impl PartialOrd for ScheduledFunctionEvent {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Default)]
pub struct FunctionScheduleQueue {
    heap: BinaryHeap<ScheduledFunctionEvent>,
    by_name: BTreeMap<String, Vec<u64>>,
    next_order: u64,
}

impl FunctionScheduleQueue {
    pub fn schedule(&mut self, target: String, is_tag: bool, trigger_tick: u64, replace: bool) {
        if replace {
            self.by_name.remove(&target);
            let old: Vec<_> = self.heap.drain().collect();
            for item in old {
                if item.target != target {
                    self.heap.push(item);
                }
            }
        }
        let order = self.next_order;
        self.next_order = self.next_order.wrapping_add(1);
        self.by_name
            .entry(target.clone())
            .or_default()
            .push(trigger_tick);
        self.heap.push(ScheduledFunctionEvent {
            trigger_tick,
            sub_order: order,
            target,
            is_tag,
        });
    }

    pub fn clear(&mut self, target: &str) -> usize {
        let count = self.by_name.remove(target).map_or(0, |v| v.len());
        if count > 0 {
            let old: Vec<_> = self.heap.drain().collect();
            for item in old {
                if item.target != target {
                    self.heap.push(item);
                }
            }
        }
        count
    }

    pub fn pop_due(&mut self, current_tick: u64) -> Vec<ScheduledFunctionEvent> {
        let mut due = Vec::new();
        while let Some(top) = self.heap.peek() {
            if top.trigger_tick > current_tick {
                break;
            }
            if let Some(ev) = self.heap.pop() {
                if let Some(list) = self.by_name.get_mut(&ev.target) {
                    if let Some(pos) = list.iter().position(|&t| t == ev.trigger_tick) {
                        list.remove(pos);
                    }
                    if list.is_empty() {
                        self.by_name.remove(&ev.target);
                    }
                }
                due.push(ev);
            }
        }
        due
    }
}

#[derive(Debug, Default)]
pub struct SharedFunctionManager {
    pub library: RwLock<FunctionLibrary>,
    pub schedule: Mutex<FunctionScheduleQueue>,
}

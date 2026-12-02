//! port: net.minecraft.world.ticks.LevelTicks @26.3
//! port: net.minecraft.world.ticks.ScheduledTick @26.3
//! port: net.minecraft.world.ticks.TickPriority @26.3
//!
//! Per-region deterministic scheduled tick queue (`Block` and `Fluid` ticks) plus queued
//! `BlockEventData` for pistons, note blocks, and block-event ordering without global locks.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use indexmap::IndexSet;
use lux_core::BlockPos;

pub const MAX_TICK_DRAIN: usize = 65_536;

/// Mojang `net.minecraft.world.ticks.TickPriority`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(i8)]
pub enum TickPriority {
    ExtremelyHigh = -3,
    VeryHigh = -2,
    High = -1,
    #[default]
    Normal = 0,
    Low = 1,
    VeryLow = 2,
    ExtremelyLow = 3,
}

impl TickPriority {
    pub fn by_value(v: i32) -> Self {
        match v {
            ..=-3 => Self::ExtremelyHigh,
            -2 => Self::VeryHigh,
            -1 => Self::High,
            0 => Self::Normal,
            1 => Self::Low,
            2 => Self::VeryLow,
            3.. => Self::ExtremelyLow,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TickKind {
    Block,
    Fluid,
}

/// Deterministic scheduled tick matching Mojang `ScheduledTick.DRAIN_ORDER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduledTick {
    pub trigger_tick: u64,
    pub priority: TickPriority,
    pub sub_tick_order: u64,
    pub pos: BlockPos,
    pub kind: TickKind,
    /// Block or Fluid identifier key (normalized `"minecraft:..."` static string or block registry id).
    pub target_id: i32,
}

impl Ord for ScheduledTick {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.trigger_tick
            .cmp(&other.trigger_tick)
            .then_with(|| self.priority.cmp(&other.priority))
            .then_with(|| self.sub_tick_order.cmp(&other.sub_tick_order))
    }
}

impl PartialOrd for ScheduledTick {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Mojang `net.minecraft.world.level.BlockEventData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockEventData {
    pub pos: BlockPos,
    pub block_reg_id: i32,
    pub b0: u8,
    pub b1: u8,
}

/// Per-region scheduled tick scheduler and block-event queue owned exclusively by one `RegionWorld`.
#[derive(Debug, Default)]
pub struct RegionTickAccess {
    heap: BinaryHeap<Reverse<ScheduledTick>>,
    unique_scheduled: IndexSet<(TickKind, BlockPos, i32)>,
    next_sub_tick: u64,
    to_run_this_tick: IndexSet<(TickKind, BlockPos, i32)>,
    pub block_events: VecDeque<BlockEventData>,
}

impl RegionTickAccess {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty() && self.block_events.is_empty()
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn has_scheduled_tick(&self, kind: TickKind, pos: BlockPos, target_id: i32) -> bool {
        self.unique_scheduled.contains(&(kind, pos, target_id))
    }

    pub fn will_tick_this_tick(&self, kind: TickKind, pos: BlockPos, target_id: i32) -> bool {
        self.to_run_this_tick.contains(&(kind, pos, target_id))
    }

    pub fn schedule_tick(
        &mut self,
        kind: TickKind,
        pos: BlockPos,
        target_id: i32,
        current_tick: u64,
        delay: u64,
        priority: TickPriority,
    ) {
        let key = (kind, pos, target_id);
        if !self.unique_scheduled.insert(key) {
            return;
        }
        let sub_tick_order = self.next_sub_tick;
        self.next_sub_tick = self.next_sub_tick.wrapping_add(1);
        self.heap.push(Reverse(ScheduledTick {
            trigger_tick: current_tick.saturating_add(delay),
            priority,
            sub_tick_order,
            pos,
            kind,
            target_id,
        }));
    }

    /// Collects all due ticks up to `current_tick` in exact `DRAIN_ORDER`, up to `MAX_TICK_DRAIN`.
    pub fn collect_due_ticks(&mut self, current_tick: u64) -> Vec<ScheduledTick> {
        let mut due = Vec::new();
        self.to_run_this_tick.clear();
        while due.len() < MAX_TICK_DRAIN
            && let Some(&Reverse(top)) = self.heap.peek()
        {
            if top.trigger_tick > current_tick {
                break;
            }
            self.heap.pop();
            self.unique_scheduled
                .swap_remove(&(top.kind, top.pos, top.target_id));
            self.to_run_this_tick
                .insert((top.kind, top.pos, top.target_id));
            due.push(top);
        }
        due
    }

    pub fn finish_tick(&mut self) {
        self.to_run_this_tick.clear();
    }

    pub fn push_block_event(&mut self, ev: BlockEventData) {
        if !self.block_events.contains(&ev) {
            self.block_events.push_back(ev);
        }
    }
}

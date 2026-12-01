//! port: net.minecraft.world.level.pathfinder.Path @26.3

use lux_core::{BlockPos, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockPathType {
    Blocked,
    Open,
    Walkable,
    WalkableDoor,
    Trapdoor,
    PowderSnow,
    DangerPowderSnow,
    Fence,
    Lava,
    Water,
    WaterBorder,
    Rail,
    UnpassableRail,
    DangerFire,
    DamageFire,
    DangerOther,
    DamageOther,
    DoorOpen,
    DoorWoodClosed,
    DoorIronClosed,
    Breach,
    Leaves,
    StickyHoney,
    Cocoa,
    DamageCautious,
    DangerTrapdoor,
}

impl BlockPathType {
    pub fn malus(self) -> f32 {
        match self {
            Self::Open | Self::Walkable | Self::Rail => 0.0,
            Self::Water | Self::WaterBorder => 8.0,
            Self::DangerFire | Self::DangerOther => 8.0,
            Self::DamageFire | Self::DamageOther | Self::DamageCautious => 16.0,
            Self::StickyHoney => 8.0,
            Self::Blocked
            | Self::Fence
            | Self::Lava
            | Self::DoorWoodClosed
            | Self::DoorIronClosed => -1.0,
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub pos: BlockPos,
    pub g: f32,
    pub h: f32,
    pub f: f32,
    pub came_from: Option<usize>,
    pub path_type: BlockPathType,
    pub closed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Path {
    pub nodes: Vec<BlockPos>,
    pub next_index: usize,
    pub target: Option<BlockPos>,
    pub reaches_target: bool,
}

impl Path {
    pub fn new(nodes: Vec<BlockPos>, target: BlockPos, reaches_target: bool) -> Self {
        Self {
            nodes,
            next_index: 0,
            target: Some(target),
            reaches_target,
        }
    }

    pub fn is_done(&self) -> bool {
        self.next_index >= self.nodes.len()
    }

    pub fn advance(&mut self) {
        if self.next_index < self.nodes.len() {
            self.next_index += 1;
        }
    }

    pub fn current_pos(&self) -> Option<BlockPos> {
        self.nodes.get(self.next_index).copied()
    }

    pub fn current_entity_pos(&self) -> Option<Vec3> {
        self.current_pos()
            .map(|p| Vec3::new(f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5))
    }

    pub fn remaining(&self) -> usize {
        self.nodes.len().saturating_sub(self.next_index)
    }
}

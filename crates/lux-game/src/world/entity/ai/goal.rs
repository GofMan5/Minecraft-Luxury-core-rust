//! port: net.minecraft.world.entity.ai.goal.GoalSelector @26.3
//!
//! Priority-ordered AI goal framework with mutually-exclusive flags (`Move`, `Look`, `Jump`, `Target`).

use lux_core::{BlockPos, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GoalFlags(pub u8);

impl GoalFlags {
    pub const NONE: Self = Self(0);
    pub const MOVE: Self = Self(1);
    pub const LOOK: Self = Self(2);
    pub const JUMP: Self = Self(4);
    pub const TARGET: Self = Self(8);

    pub fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalKind {
    Float,
    CreeperSwell,
    Panic {
        speed: u32,
    },
    MeleeAttack {
        speed: u32,
    },
    RangedBowAttack {
        speed: u32,
        interval: i32,
        range: i32,
    },
    Tempt {
        speed: u32,
    },
    Breed {
        speed: u32,
    },
    WaterAvoidingRandomStroll {
        speed: u32,
    },
    LookAtPlayer {
        range: i32,
    },
    RandomLookAround,
    NearestAttackableTarget {
        attack_players: bool,
        attack_monsters: bool,
    },
    HurtByTarget,
}

impl GoalKind {
    pub fn flags(&self) -> GoalFlags {
        match self {
            Self::Float => GoalFlags(GoalFlags::JUMP.0),
            Self::CreeperSwell => GoalFlags(GoalFlags::MOVE.0),
            Self::Panic { .. } | Self::WaterAvoidingRandomStroll { .. } => {
                GoalFlags(GoalFlags::MOVE.0)
            }
            Self::MeleeAttack { .. }
            | Self::RangedBowAttack { .. }
            | Self::Tempt { .. }
            | Self::Breed { .. } => GoalFlags(GoalFlags::MOVE.0 | GoalFlags::LOOK.0),
            Self::LookAtPlayer { .. } | Self::RandomLookAround => GoalFlags(GoalFlags::LOOK.0),
            Self::NearestAttackableTarget { .. } | Self::HurtByTarget => {
                GoalFlags(GoalFlags::TARGET.0)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct GoalSlot {
    pub priority: i32,
    pub kind: GoalKind,
    pub running: bool,
    pub cooldown: i32,
    pub active_ticks: i32,
    pub target_pos: Option<BlockPos>,
    pub look_pos: Option<Vec3>,
}

impl GoalSlot {
    pub fn new(priority: i32, kind: GoalKind) -> Self {
        Self {
            priority,
            kind,
            running: false,
            cooldown: 0,
            active_ticks: 0,
            target_pos: None,
            look_pos: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GoalSelector {
    pub slots: Vec<GoalSlot>,
    pub locked_flags: GoalFlags,
}

impl GoalSelector {
    pub fn add_goal(&mut self, priority: i32, kind: GoalKind) {
        self.slots.push(GoalSlot::new(priority, kind));
        self.slots.sort_by_key(|s| s.priority);
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.locked_flags = GoalFlags::NONE;
    }

    pub fn active_goals(&self) -> impl Iterator<Item = &GoalKind> {
        self.slots.iter().filter(|s| s.running).map(|s| &s.kind)
    }
}

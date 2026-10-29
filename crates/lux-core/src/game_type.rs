//! port: net.minecraft.world.level.GameType @26.3 h=95f3b59c

/// Player game mode. Network id = discriminant.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(u8)]
pub enum GameType {
    #[default]
    Survival = 0,
    Creative = 1,
    Adventure = 2,
    Spectator = 3,
}

impl GameType {
    pub const DEFAULT_MODE: GameType = GameType::Survival;
    pub const VALUES: [GameType; 4] = [
        GameType::Survival,
        GameType::Creative,
        GameType::Adventure,
        GameType::Spectator,
    ];

    // port: net.minecraft.world.level.GameType#getId h=4a65f103
    pub fn get_id(self) -> i32 {
        self as i32
    }

    // port: net.minecraft.world.level.GameType#getName h=9825e9b7
    pub fn get_name(self) -> &'static str {
        match self {
            GameType::Survival => "survival",
            GameType::Creative => "creative",
            GameType::Adventure => "adventure",
            GameType::Spectator => "spectator",
        }
    }

    // port: net.minecraft.world.level.GameType#isBlockPlacingRestricted h=268d7675
    pub fn is_block_placing_restricted(self) -> bool {
        matches!(self, GameType::Adventure | GameType::Spectator)
    }

    // port: net.minecraft.world.level.GameType#isCreative h=da9a0217
    pub fn is_creative(self) -> bool {
        self == GameType::Creative
    }

    // port: net.minecraft.world.level.GameType#isSurvival h=7544e5a4
    pub fn is_survival(self) -> bool {
        matches!(self, GameType::Survival | GameType::Adventure)
    }

    /// Out-of-range ids map to `SURVIVAL` (`ByIdMap.OutOfBoundsStrategy.ZERO`).
    // port: net.minecraft.world.level.GameType#byId h=7103d013
    pub fn by_id(id: i32) -> GameType {
        usize::try_from(id)
            .ok()
            .and_then(|i| Self::VALUES.get(i).copied())
            .unwrap_or(GameType::Survival)
    }

    // port: net.minecraft.world.level.GameType#byName(String,GameType) h=4fc75cb6
    pub fn by_name(name: &str) -> Option<GameType> {
        Self::VALUES.into_iter().find(|g| g.get_name() == name)
    }

    // port: net.minecraft.world.level.GameType#isValidId h=369e0e7c
    pub fn is_valid_id(id: i32) -> bool {
        (0..4).contains(&id)
    }
}

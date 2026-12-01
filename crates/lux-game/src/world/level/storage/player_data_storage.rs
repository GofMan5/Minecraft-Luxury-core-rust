//! port: net.minecraft.world.level.storage.PlayerDataStorage @26.3

use std::fs;
use std::io::{self, BufReader};
use std::path::PathBuf;

use lux_core::{GameType, Vec3};
use lux_data::version;
use lux_jcompat::JavaString;
use lux_nbt::io::{read_compressed, write_compressed};
use lux_nbt::{CompoundTag, ListTag, NbtAccounter, Tag};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct PlayerSavedData {
    pub pos: Vec3,
    pub y_rot: f32,
    pub x_rot: f32,
    pub game_mode: GameType,
    pub dimension: String,
    pub health: f32,
    pub food_level: i32,
    pub selected_slot: i32,
    pub inventory: ListTag,
}

impl PlayerSavedData {
    pub fn to_nbt(&self) -> CompoundTag {
        let mut root = CompoundTag::new();
        root.insert("DataVersion", Tag::Int(version::DATA_VERSION));

        let mut pos_list = ListTag::new();
        pos_list.push_and_unwrap(Tag::Double(self.pos.x));
        pos_list.push_and_unwrap(Tag::Double(self.pos.y));
        pos_list.push_and_unwrap(Tag::Double(self.pos.z));
        root.insert("Pos", Tag::List(pos_list));

        let mut motion = ListTag::new();
        motion.push_and_unwrap(Tag::Double(0.0));
        motion.push_and_unwrap(Tag::Double(0.0));
        motion.push_and_unwrap(Tag::Double(0.0));
        root.insert("Motion", Tag::List(motion));

        let mut rot = ListTag::new();
        rot.push_and_unwrap(Tag::Float(self.y_rot));
        rot.push_and_unwrap(Tag::Float(self.x_rot));
        root.insert("Rotation", Tag::List(rot));

        root.insert(
            "Dimension",
            Tag::String(JavaString::from(self.dimension.as_str())),
        );
        root.insert("playerGameType", Tag::Int(self.game_mode.get_id()));
        root.insert("Health", Tag::Float(self.health));
        root.insert("foodLevel", Tag::Int(self.food_level));
        root.insert("SelectedItemSlot", Tag::Int(self.selected_slot));
        root.insert("Inventory", Tag::List(self.inventory.clone()));
        root
    }

    pub fn from_nbt(root: &CompoundTag) -> Option<Self> {
        let mut owned = root.clone();
        let ver = lux_datafix::DataFixer::read_data_version(&owned);
        if ver < version::DATA_VERSION {
            lux_datafix::DataFixer::new_vanilla().update(
                lux_datafix::DataFixType::Player,
                &mut owned,
                ver,
                version::DATA_VERSION,
            );
        }
        let root = &owned;
        let mut pos = Vec3::ZERO;
        if let Some(Tag::List(list)) = root.get("Pos")
            && list.0.len() == 3
        {
            let vals: Vec<f64> = list
                .0
                .iter()
                .filter_map(|t| match t {
                    Tag::Double(d) => Some(*d),
                    Tag::Float(f) => Some(f64::from(*f)),
                    _ => None,
                })
                .collect();
            if vals.len() == 3 {
                pos = Vec3::new(vals[0], vals[1], vals[2]);
            }
        } else {
            return None;
        }

        let mut y_rot = 0.0f32;
        let mut x_rot = 0.0f32;
        if let Some(Tag::List(rot)) = root.get("Rotation")
            && rot.0.len() == 2
        {
            let vals: Vec<f32> = rot
                .0
                .iter()
                .filter_map(|t| match t {
                    Tag::Float(f) => Some(*f),
                    Tag::Double(d) => Some(*d as f32),
                    _ => None,
                })
                .collect();
            if vals.len() == 2 {
                y_rot = vals[0];
                x_rot = vals[1];
            }
        }

        let game_mode = match root.get("playerGameType") {
            Some(Tag::Int(id)) => GameType::by_id(*id),
            _ => GameType::Survival,
        };
        let dimension = match root.get("Dimension") {
            Some(Tag::String(s)) => s.as_str().unwrap_or("minecraft:overworld").to_string(),
            _ => "minecraft:overworld".to_string(),
        };
        let health = match root.get("Health") {
            Some(Tag::Float(h)) => *h,
            _ => 20.0,
        };
        let food_level = match root.get("foodLevel") {
            Some(Tag::Int(f)) => *f,
            _ => 20,
        };
        let selected_slot = match root.get("SelectedItemSlot") {
            Some(Tag::Int(s)) => *s,
            _ => 0,
        };
        let inventory = match root.get("Inventory") {
            Some(Tag::List(l)) => l.clone(),
            _ => ListTag::new(),
        };

        Some(Self {
            pos,
            y_rot,
            x_rot,
            game_mode,
            dimension,
            health,
            food_level,
            selected_slot,
            inventory,
        })
    }
}

/// Manages gzipped `<world>/playerdata/<uuid>.dat` atomic saves & loads.
#[derive(Debug, Clone)]
pub struct PlayerDataStorage {
    pub playerdata_dir: PathBuf,
}

impl PlayerDataStorage {
    pub fn new(playerdata_dir: PathBuf) -> Self {
        Self { playerdata_dir }
    }

    fn path_for(&self, uuid: Uuid) -> PathBuf {
        self.playerdata_dir.join(format!("{uuid}.dat"))
    }

    pub fn load(&self, uuid: Uuid) -> io::Result<Option<PlayerSavedData>> {
        let dst = self.path_for(uuid);
        let old = self.playerdata_dir.join(format!("{uuid}.dat_old"));
        let path = if dst.is_file() {
            dst
        } else if old.is_file() {
            old
        } else {
            return Ok(None);
        };
        let file = fs::File::open(path)?;
        let mut acc = NbtAccounter::unlimited_heap();
        let root = read_compressed(BufReader::new(file), &mut acc)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        Ok(PlayerSavedData::from_nbt(&root))
    }

    pub fn save(&self, uuid: Uuid, data: &PlayerSavedData) -> io::Result<()> {
        fs::create_dir_all(&self.playerdata_dir)?;
        let dst = self.path_for(uuid);
        let tmp = self.playerdata_dir.join(format!("{uuid}.dat_tmp"));
        let old = self.playerdata_dir.join(format!("{uuid}.dat_old"));

        {
            let file = fs::File::create(&tmp)?;
            write_compressed(&data.to_nbt(), file)?;
        }
        if dst.is_file() {
            let _ = fs::remove_file(&old);
            fs::rename(&dst, &old)?;
        }
        fs::rename(&tmp, &dst)?;
        Ok(())
    }
}

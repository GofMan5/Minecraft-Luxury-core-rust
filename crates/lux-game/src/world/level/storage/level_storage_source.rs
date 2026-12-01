//! port: net.minecraft.world.level.storage.LevelStorageSource @26.3

use std::fs;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use lux_core::{GameType, Vec3};
use lux_data::version;
use lux_jcompat::JavaString;
use lux_nbt::io::{read_compressed, write_compressed};
use lux_nbt::{CompoundTag, NbtAccounter, Tag};
use lux_protocol::packets::play::Difficulty;

/// Persisted world metadata stored inside `<world>/level.dat` (`Data` compound).
#[derive(Debug, Clone)]
pub struct PrimaryLevelData {
    pub level_name: String,
    pub seed: i64,
    pub spawn_pos: Vec3,
    pub spawn_yaw: f32,
    pub spawn_pitch: f32,
    pub game_time: i64,
    pub day_time: i64,
    pub game_type: GameType,
    pub difficulty: Difficulty,
}

impl Default for PrimaryLevelData {
    fn default() -> Self {
        Self {
            level_name: "world".into(),
            seed: 0,
            spawn_pos: Vec3::new(0.5, -60.0, 0.5),
            spawn_yaw: 0.0,
            spawn_pitch: 0.0,
            game_time: 0,
            day_time: 0,
            game_type: GameType::Creative,
            difficulty: Difficulty::Normal,
        }
    }
}

impl PrimaryLevelData {
    pub fn to_nbt(&self) -> CompoundTag {
        let mut ver = CompoundTag::new();
        ver.insert("Id", Tag::Int(version::DATA_VERSION));
        ver.insert("Name", Tag::String(JavaString::from(version::NAME)));
        ver.insert(
            "Series",
            Tag::String(JavaString::from(version::DATA_VERSION_SERIES)),
        );
        ver.insert("Snapshot", Tag::Byte(0));

        let mut gen_opts = CompoundTag::new();
        gen_opts.insert("seed", Tag::Long(self.seed));
        gen_opts.insert("generate_features", Tag::Byte(0));
        gen_opts.insert("bonus_chest", Tag::Byte(0));

        let mut spawn = CompoundTag::new();
        spawn.insert(
            "dimension",
            Tag::String(JavaString::from("minecraft:overworld")),
        );
        spawn.insert(
            "pos",
            Tag::IntArray(vec![
                self.spawn_pos.x.floor() as i32,
                self.spawn_pos.y.floor() as i32,
                self.spawn_pos.z.floor() as i32,
            ]),
        );
        spawn.insert("yaw", Tag::Float(self.spawn_yaw));
        spawn.insert("pitch", Tag::Float(self.spawn_pitch));

        let mut data = CompoundTag::new();
        data.insert("DataVersion", Tag::Int(version::DATA_VERSION));
        data.insert("version", Tag::Int(19133));
        data.insert(
            "LevelName",
            Tag::String(JavaString::from(self.level_name.as_str())),
        );
        data.insert("Time", Tag::Long(self.game_time));
        data.insert("DayTime", Tag::Long(self.day_time));
        data.insert("GameType", Tag::Int(self.game_type.get_id()));
        data.insert("Difficulty", Tag::Byte(self.difficulty as i8));
        data.insert("SpawnX", Tag::Int(self.spawn_pos.x.floor() as i32));
        data.insert("SpawnY", Tag::Int(self.spawn_pos.y.floor() as i32));
        data.insert("SpawnZ", Tag::Int(self.spawn_pos.z.floor() as i32));
        data.insert("spawn", Tag::Compound(spawn));
        data.insert("Version", Tag::Compound(ver));
        data.insert("WorldGenSettings", Tag::Compound(gen_opts));

        let mut root = CompoundTag::new();
        root.insert("Data", Tag::Compound(data));
        root
    }

    pub fn from_nbt(root: &CompoundTag) -> Option<Self> {
        let mut owned = root.clone();
        let ver = lux_datafix::DataFixer::read_data_version(&owned);
        if ver < version::DATA_VERSION {
            lux_datafix::DataFixer::new_vanilla().update(
                lux_datafix::DataFixType::Level,
                &mut owned,
                ver,
                version::DATA_VERSION,
            );
        }
        let Some(Tag::Compound(data)) = owned.get("Data") else {
            return None;
        };
        let mut out = Self::default();
        if let Some(Tag::String(name)) = data.get("LevelName")
            && let Some(s) = name.as_str()
        {
            out.level_name = s.to_string();
        }
        if let Some(Tag::Long(t)) = data.get("Time") {
            out.game_time = *t;
        }
        if let Some(Tag::Long(dt)) = data.get("DayTime") {
            out.day_time = *dt;
        }
        if let Some(Tag::Int(gt)) = data.get("GameType") {
            out.game_type = GameType::by_id(*gt);
        }
        if let Some(Tag::Byte(diff)) = data.get("Difficulty") {
            out.difficulty = match *diff {
                0 => Difficulty::Peaceful,
                1 => Difficulty::Easy,
                3 => Difficulty::Hard,
                _ => Difficulty::Normal,
            };
        }
        if let Some(Tag::Compound(wgs)) = data.get("WorldGenSettings")
            && let Some(Tag::Long(seed)) = wgs.get("seed")
        {
            out.seed = *seed;
        }
        if let Some(Tag::Compound(sp)) = data.get("spawn") {
            if let Some(Tag::IntArray(arr)) = sp.get("pos")
                && arr.len() == 3
            {
                out.spawn_pos = Vec3::new(
                    f64::from(arr[0]) + 0.5,
                    f64::from(arr[1]),
                    f64::from(arr[2]) + 0.5,
                );
            }
            if let Some(Tag::Float(yaw)) = sp.get("yaw") {
                out.spawn_yaw = *yaw;
            }
            if let Some(Tag::Float(pitch)) = sp.get("pitch") {
                out.spawn_pitch = *pitch;
            }
        } else if let (Some(Tag::Int(sx)), Some(Tag::Int(sy)), Some(Tag::Int(sz))) =
            (data.get("SpawnX"), data.get("SpawnY"), data.get("SpawnZ"))
        {
            out.spawn_pos = Vec3::new(f64::from(*sx) + 0.5, f64::from(*sy), f64::from(*sz) + 0.5);
        }
        Some(out)
    }
}

/// Directory handle for `<world>/level.dat`, `<world>/region/`, and `<world>/playerdata/`.
#[derive(Debug, Clone)]
pub struct LevelStorageAccess {
    pub level_dir: PathBuf,
}

impl LevelStorageAccess {
    pub fn new(level_dir: PathBuf) -> Self {
        Self { level_dir }
    }

    pub fn region_dir(&self) -> PathBuf {
        self.level_dir.join("region")
    }

    pub fn playerdata_dir(&self) -> PathBuf {
        self.level_dir.join("playerdata")
    }

    pub fn level_dat_path(&self) -> PathBuf {
        self.level_dir.join("level.dat")
    }

    pub fn ensure_dirs(&self) -> io::Result<()> {
        fs::create_dir_all(&self.level_dir)?;
        fs::create_dir_all(self.region_dir())?;
        fs::create_dir_all(self.playerdata_dir())?;
        Ok(())
    }

    pub fn load_level_data(&self) -> io::Result<Option<PrimaryLevelData>> {
        let p = self.level_dat_path();
        let fallback = self.level_dir.join("level.dat_old");
        let path = if p.is_file() {
            p
        } else if fallback.is_file() {
            fallback
        } else {
            return Ok(None);
        };
        let file = fs::File::open(path)?;
        let mut acc = NbtAccounter::unlimited_heap();
        let root = read_compressed(BufReader::new(file), &mut acc)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        Ok(PrimaryLevelData::from_nbt(&root))
    }

    /// Atomic vanilla `Util.safeReplaceFile` save pattern (`level.dat_new` -> `level.dat_old` -> `level.dat`).
    pub fn save_level_data(&self, data: &PrimaryLevelData) -> io::Result<()> {
        self.ensure_dirs()?;
        let cur = self.level_dir.join("level.dat");
        let tmp = self.level_dir.join("level.dat_new");
        let old = self.level_dir.join("level.dat_old");

        {
            let file = fs::File::create(&tmp)?;
            write_compressed(&data.to_nbt(), file)?;
        }
        if cur.is_file() {
            let _ = fs::remove_file(&old);
            fs::rename(&cur, &old)?;
        }
        fs::rename(&tmp, &cur)?;
        Ok(())
    }
}

/// Top-level factory opening a named world save under `<server_dir>/<level_name>`.
pub struct LevelStorageSource {
    pub saves_root: PathBuf,
}

impl LevelStorageSource {
    pub fn new(saves_root: &Path) -> Self {
        Self {
            saves_root: saves_root.to_path_buf(),
        }
    }

    pub fn create_access(&self, level_name: &str) -> LevelStorageAccess {
        LevelStorageAccess::new(self.saves_root.join(level_name))
    }
}

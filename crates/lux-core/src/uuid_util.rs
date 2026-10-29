//! port: net.minecraft.core.UUIDUtil @26.3 h=87f7843e

use md5::{Digest, Md5};
use uuid::Uuid;

use crate::game_profile::GameProfile;

pub const UUID_BYTES: usize = 16;

// port: net.minecraft.core.UUIDUtil#uuidFromIntArray h=4b5c6666
pub fn uuid_from_int_array(a: [i32; 4]) -> Uuid {
    let hi = (i64::from(a[0]) << 32) | (i64::from(a[1]) & 0xFFFF_FFFF);
    let lo = (i64::from(a[2]) << 32) | (i64::from(a[3]) & 0xFFFF_FFFF);
    Uuid::from_u64_pair(hi as u64, lo as u64)
}

// port: net.minecraft.core.UUIDUtil#uuidToIntArray h=45a169fc
pub fn uuid_to_int_array(uuid: Uuid) -> [i32; 4] {
    let (hi, lo) = uuid.as_u64_pair();
    [(hi >> 32) as i32, hi as i32, (lo >> 32) as i32, lo as i32]
}

// port: net.minecraft.core.UUIDUtil#uuidToByteArray h=8a67ba1f
pub fn uuid_to_byte_array(uuid: Uuid) -> [u8; 16] {
    *uuid.as_bytes()
}

/// Java `UUID.nameUUIDFromBytes`: MD5 with version 3 / IETF variant bits.
// port: net.minecraft.core.UUIDUtil#createOfflinePlayerUUID h=27579443
pub fn create_offline_player_uuid(player_name: &str) -> Uuid {
    let digest: [u8; 16] = Md5::digest(format!("OfflinePlayer:{player_name}").as_bytes()).into();
    uuid::Builder::from_md5_bytes(digest).into_uuid()
}

// port: net.minecraft.core.UUIDUtil#createOfflineProfile h=ec17f197
pub fn create_offline_profile(player_name: &str) -> GameProfile {
    GameProfile::new(create_offline_player_uuid(player_name), player_name)
}

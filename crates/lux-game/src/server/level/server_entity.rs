//! port: net.minecraft.server.level.ServerEntity @26.3

use std::sync::OnceLock;

use lux_core::Vec3;
use lux_data::builtin_registries::{ATTRIBUTE, ENTITY_TYPE};
use lux_data::entity_data::{avatar as ad, entity as ed, living_entity as ld};
use lux_protocol::codec::{Angle, LpVec3};
use lux_protocol::frame::PreparedFrame;
use lux_protocol::packets::play::{
    AddEntity, AttributeSnapshot, BundleDelimiter, EntityDataEntry, EntityDataValue,
    EntityPositionSync, MoveEntityPos, MoveEntityPosRot, MoveEntityRot, PositionPath,
    RemoveEntities, RotateHead, SetEntityData, UpdateAttributes, VecDelta,
};

use crate::runtime::entity_dir::EntitySnapshot;
use crate::server::network::connection::ConnRef;

const ENTITY_POSITION_EPSILON_SQ: f64 = 7.629_394_5E-6;

#[inline]
fn bundle_delimiter_frame() -> Option<&'static PreparedFrame> {
    static DELIM: OnceLock<Option<PreparedFrame>> = OnceLock::new();
    DELIM
        .get_or_init(|| PreparedFrame::new(&BundleDelimiter).ok())
        .as_ref()
}

/// `Math.round(double)`: half-up quantization for `VecDeltaCodec`.
fn java_round(v: f64) -> i64 {
    let f = v.floor();
    (if v - f >= 0.5 { f + 1.0 } else { f }) as i64
}

#[derive(Debug, Clone)]
pub struct ServerEntity {
    pub entity_id: i32,
    pub update_interval: i32,
    pub base_pos: Vec3,
    pub last_sent_y_rot: Angle,
    pub last_sent_x_rot: Angle,
    pub last_sent_head_rot: Angle,
    pub tick_count: i32,
    pub teleport_delay: i32,
    pub last_shared_flags: i8,
    pub last_pose: i32,
    pub last_health: f32,
    pub last_skin_parts: u8,
    pub last_main_hand: i32,
    pub last_sim_version: u64,
}

impl ServerEntity {
    pub fn from_snapshot(snap: &EntitySnapshot) -> Self {
        Self {
            entity_id: snap.entity_id,
            update_interval: if snap.is_player { 2 } else { 3 },
            base_pos: snap.pos,
            last_sent_y_rot: Angle::from_degrees(snap.y_rot),
            last_sent_x_rot: Angle::from_degrees(snap.x_rot),
            last_sent_head_rot: Angle::from_degrees(snap.y_head_rot),
            tick_count: 0,
            teleport_delay: 0,
            last_shared_flags: snap.shared_flags,
            last_pose: snap.pose,
            last_health: snap.health,
            last_skin_parts: snap.skin_parts,
            last_main_hand: snap.main_hand as i32,
            last_sim_version: snap.sim_data_version,
        }
    }

    /// Builds and sends the vanilla pairing bundle (`docs/protocol/05` §2.13), sharing the
    /// serialized `AddEntity` + `SetEntityData` + `UpdateAttributes` frames across all viewers.
    // port: net.minecraft.server.level.ServerEntity#addPairing h=3abb4e53
    pub fn send_pairing(viewer: &ConnRef, target: &EntitySnapshot) {
        let frames = target.pairing_packets_or_init(|| {
            let entity_type = if target.is_player {
                ENTITY_TYPE
                    .id("minecraft:player")
                    .expect("minecraft:player entity type")
            } else {
                target.entity_type_id
            };

            let mut data_items = Vec::new();
            if target.is_player {
                if target.shared_flags != 0 {
                    data_items.push(EntityDataEntry {
                        index: ed::DATA_SHARED_FLAGS_ID.id,
                        serializer: ed::DATA_SHARED_FLAGS_ID.serializer,
                        value: EntityDataValue::Byte(target.shared_flags),
                    });
                }
                if target.pose != 0 {
                    data_items.push(EntityDataEntry {
                        index: ed::DATA_POSE.id,
                        serializer: ed::DATA_POSE.serializer,
                        value: EntityDataValue::VarInt(target.pose),
                    });
                }
                data_items.push(EntityDataEntry {
                    index: ld::DATA_HEALTH_ID.id,
                    serializer: ld::DATA_HEALTH_ID.serializer,
                    value: EntityDataValue::Float(target.health),
                });
                if target.main_hand as i32 != 1 {
                    data_items.push(EntityDataEntry {
                        index: ad::DATA_PLAYER_MAIN_HAND.id,
                        serializer: ad::DATA_PLAYER_MAIN_HAND.serializer,
                        value: EntityDataValue::VarInt(target.main_hand as i32),
                    });
                }
                if target.skin_parts != 0 {
                    data_items.push(EntityDataEntry {
                        index: ad::DATA_PLAYER_MODE_CUSTOMISATION.id,
                        serializer: ad::DATA_PLAYER_MODE_CUSTOMISATION.serializer,
                        value: EntityDataValue::Byte(target.skin_parts as i8),
                    });
                }
            } else if !target.sim_data.is_empty() {
                data_items.extend_from_slice(&target.sim_data);
            }

            let mut attrs = Vec::new();
            if target.is_player {
                if let Some(max_hp) = ATTRIBUTE.id("minecraft:max_health") {
                    attrs.push(AttributeSnapshot {
                        attribute: max_hp,
                        base: 20.0,
                        modifiers: Vec::new(),
                    });
                }
                if let Some(speed) = ATTRIBUTE.id("minecraft:movement_speed") {
                    attrs.push(AttributeSnapshot {
                        attribute: speed,
                        base: 0.1,
                        modifiers: Vec::new(),
                    });
                }
            }

            let mut built = Vec::with_capacity(3);
            if let Ok(f) = PreparedFrame::new(&AddEntity {
                id: target.entity_id,
                uuid: target.uuid,
                entity_type,
                x: target.pos.x,
                y: target.pos.y,
                z: target.pos.z,
                movement: LpVec3([
                    target.delta_movement.x,
                    target.delta_movement.y,
                    target.delta_movement.z,
                ]),
                x_rot: Angle::from_degrees(target.x_rot),
                y_rot: Angle::from_degrees(target.y_rot),
                y_head_rot: Angle::from_degrees(target.y_head_rot),
                data: target.extra_data,
            }) {
                built.push(f);
            }
            if !data_items.is_empty()
                && let Ok(f) = PreparedFrame::new(&SetEntityData {
                    id: target.entity_id,
                    items: data_items,
                })
            {
                built.push(f);
            }
            if !attrs.is_empty()
                && let Ok(f) = PreparedFrame::new(&UpdateAttributes {
                    entity_id: target.entity_id,
                    attributes: attrs,
                })
            {
                built.push(f);
            }
            built
        });

        if let Some(delim) = bundle_delimiter_frame() {
            viewer.send(delim.clone());
        }
        for frame in frames {
            viewer.send(frame.clone());
        }
        if let Some(delim) = bundle_delimiter_frame() {
            viewer.send(delim.clone());
        }
    }

    // port: net.minecraft.server.level.ServerEntity#removePairing h=86d4643c
    pub fn send_remove(viewer: &ConnRef, entity_id: i32) {
        if let Ok(frame) = PreparedFrame::new(&RemoveEntities {
            entity_ids: vec![lux_protocol::codec::VarInt(entity_id)],
        }) {
            viewer.send(frame);
        }
    }

    /// Computes and sends incremental updates for `target` to `viewer` (`docs/protocol/05` §2.7).
    // port: net.minecraft.server.level.ServerEntity#sendChanges h=5e04a58e
    pub fn send_changes(&mut self, viewer: &ConnRef, target: &EntitySnapshot) {
        let mut dirty_data = Vec::new();
        if target.is_player {
            if target.shared_flags != self.last_shared_flags {
                self.last_shared_flags = target.shared_flags;
                dirty_data.push(EntityDataEntry {
                    index: ed::DATA_SHARED_FLAGS_ID.id,
                    serializer: ed::DATA_SHARED_FLAGS_ID.serializer,
                    value: EntityDataValue::Byte(target.shared_flags),
                });
            }
            if target.pose != self.last_pose {
                self.last_pose = target.pose;
                dirty_data.push(EntityDataEntry {
                    index: ed::DATA_POSE.id,
                    serializer: ed::DATA_POSE.serializer,
                    value: EntityDataValue::VarInt(target.pose),
                });
            }
            if (target.health - self.last_health).abs() > 1.0e-5 {
                self.last_health = target.health;
                dirty_data.push(EntityDataEntry {
                    index: ld::DATA_HEALTH_ID.id,
                    serializer: ld::DATA_HEALTH_ID.serializer,
                    value: EntityDataValue::Float(target.health),
                });
            }
            if target.main_hand as i32 != self.last_main_hand {
                self.last_main_hand = target.main_hand as i32;
                dirty_data.push(EntityDataEntry {
                    index: ad::DATA_PLAYER_MAIN_HAND.id,
                    serializer: ad::DATA_PLAYER_MAIN_HAND.serializer,
                    value: EntityDataValue::VarInt(self.last_main_hand),
                });
            }
            if target.skin_parts != self.last_skin_parts {
                self.last_skin_parts = target.skin_parts;
                dirty_data.push(EntityDataEntry {
                    index: ad::DATA_PLAYER_MODE_CUSTOMISATION.id,
                    serializer: ad::DATA_PLAYER_MODE_CUSTOMISATION.serializer,
                    value: EntityDataValue::Byte(target.skin_parts as i8),
                });
            }
        } else if target.sim_data_version != self.last_sim_version {
            dirty_data.extend_from_slice(&target.sim_data);
            self.last_sim_version = target.sim_data_version;
        }

        if self.tick_count % self.update_interval == 0 || !dirty_data.is_empty() {
            self.teleport_delay += 1;

            let y_rot_packed = Angle::from_degrees(target.y_rot);
            let x_rot_packed = Angle::from_degrees(target.x_rot);
            let rot_changed = (i32::from(y_rot_packed.0) - i32::from(self.last_sent_y_rot.0)).abs()
                >= 1
                || (i32::from(x_rot_packed.0) - i32::from(self.last_sent_x_rot.0)).abs() >= 1;

            let dx = target.pos.x - self.base_pos.x;
            let dy = target.pos.y - self.base_pos.y;
            let dz = target.pos.z - self.base_pos.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            let pos_changed = dist_sq >= ENTITY_POSITION_EPSILON_SQ;

            let force_sync = self.teleport_delay > 400;

            if force_sync {
                self.teleport_delay = 0;
                if let Ok(f) = PreparedFrame::new(&EntityPositionSync {
                    id: target.entity_id,
                    path: PositionPath::Linear([target.pos.x, target.pos.y, target.pos.z]),
                    y_rot: target.y_rot,
                    x_rot: target.x_rot,
                    on_ground: target.on_ground,
                }) {
                    viewer.send(f);
                }
                self.base_pos = target.pos;
                self.last_sent_y_rot = y_rot_packed;
                self.last_sent_x_rot = x_rot_packed;
            } else if pos_changed {
                let qx = java_round(target.pos.x * 4096.0) - java_round(self.base_pos.x * 4096.0);
                let qy = java_round(target.pos.y * 4096.0) - java_round(self.base_pos.y * 4096.0);
                let qz = java_round(target.pos.z * 4096.0) - java_round(self.base_pos.z * 4096.0);
                if let (Ok(xa), Ok(ya), Ok(za)) =
                    (i16::try_from(qx), i16::try_from(qy), i16::try_from(qz))
                {
                    let delta = VecDelta::Linear { xa, ya, za };
                    let sent = if rot_changed {
                        PreparedFrame::new(&MoveEntityPosRot {
                            entity_id: target.entity_id,
                            delta,
                            y_rot: y_rot_packed.0,
                            x_rot: x_rot_packed.0,
                            on_ground: target.on_ground,
                        })
                    } else {
                        PreparedFrame::new(&MoveEntityPos {
                            entity_id: target.entity_id,
                            delta,
                            on_ground: target.on_ground,
                        })
                    };
                    if let Ok(f) = sent {
                        viewer.send(f);
                    }
                    self.base_pos = target.pos;
                    if rot_changed {
                        self.last_sent_y_rot = y_rot_packed;
                        self.last_sent_x_rot = x_rot_packed;
                    }
                } else {
                    self.teleport_delay = 0;
                    if let Ok(f) = PreparedFrame::new(&EntityPositionSync {
                        id: target.entity_id,
                        path: PositionPath::Linear([target.pos.x, target.pos.y, target.pos.z]),
                        y_rot: target.y_rot,
                        x_rot: target.x_rot,
                        on_ground: target.on_ground,
                    }) {
                        viewer.send(f);
                    }
                    self.base_pos = target.pos;
                    self.last_sent_y_rot = y_rot_packed;
                    self.last_sent_x_rot = x_rot_packed;
                }
            } else if rot_changed {
                if let Ok(f) = PreparedFrame::new(&MoveEntityRot {
                    entity_id: target.entity_id,
                    on_ground: target.on_ground,
                    y_rot: y_rot_packed.0,
                    x_rot: x_rot_packed.0,
                }) {
                    viewer.send(f);
                }
                self.last_sent_y_rot = y_rot_packed;
                self.last_sent_x_rot = x_rot_packed;
            }

            if !dirty_data.is_empty()
                && let Ok(f) = PreparedFrame::new(&SetEntityData {
                    id: target.entity_id,
                    items: dirty_data,
                })
            {
                viewer.send(f);
            }

            let head_packed = Angle::from_degrees(target.y_head_rot);
            if (i32::from(head_packed.0) - i32::from(self.last_sent_head_rot.0)).abs() >= 1 {
                if let Ok(f) = PreparedFrame::new(&RotateHead {
                    entity_id: target.entity_id,
                    y_head_rot: head_packed,
                }) {
                    viewer.send(f);
                }
                self.last_sent_head_rot = head_packed;
            }
        }

        self.tick_count = self.tick_count.wrapping_add(1);
    }
}

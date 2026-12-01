//! port: net.minecraft.gametest.framework @26.3
//! Lightweight GameTest harness for validating multi-tick gameplay, commands, redstone, and
//! cross-region behavior in both `ThreadingMode::Sequential` and `ThreadingMode::Regional`.

use std::sync::Arc;

use lux_core::{BlockPos, Identifier, Vec3};

use crate::commands::command_source_stack::{CommandRuntime, CommandSourceStack};
use crate::world::level::block_state_props::block_name;

/// Context passed into individual GameTest functions.
pub struct GameTestHelper {
    pub origin: BlockPos,
    pub runtime: Arc<dyn CommandRuntime>,
    pub source: CommandSourceStack,
    pub ticks_run: u64,
}

impl GameTestHelper {
    pub fn new(origin: BlockPos, runtime: Arc<dyn CommandRuntime>) -> Self {
        let source = CommandSourceStack::for_console(Arc::clone(&runtime)).with_pos(Vec3::new(
            f64::from(origin.x) + 0.5,
            f64::from(origin.y),
            f64::from(origin.z) + 0.5,
        ));
        Self {
            origin,
            runtime,
            source,
            ticks_run: 0,
        }
    }

    /// Converts a test-relative coordinate `(dx, dy, dz)` into world `BlockPos`.
    pub fn absolute_pos(&self, dx: i32, dy: i32, dz: i32) -> BlockPos {
        BlockPos::new(self.origin.x + dx, self.origin.y + dy, self.origin.z + dz)
    }

    pub fn set_block(&self, dx: i32, dy: i32, dz: i32, block_id: &str) -> Result<(), String> {
        let pos = self.absolute_pos(dx, dy, dz);
        let res = self.run_command(&format!(
            "setblock {} {} {} {block_id}",
            pos.x, pos.y, pos.z
        ));
        if res > 0 {
            Ok(())
        } else {
            Err(format!("setblock {block_id} failed at {pos}"))
        }
    }

    pub fn block_state(&self, dx: i32, dy: i32, dz: i32) -> u16 {
        let pos = self.absolute_pos(dx, dy, dz);
        self.runtime.chunks().get_block_state_at(pos)
    }

    pub fn assert_block_present(
        &self,
        dx: i32,
        dy: i32,
        dz: i32,
        expected: &str,
    ) -> Result<(), String> {
        let actual_id = self.block_state(dx, dy, dz);
        let actual = block_name(actual_id);
        let exp_id = expected.strip_prefix("minecraft:").unwrap_or(expected);
        let act_id = actual.strip_prefix("minecraft:").unwrap_or(actual);
        if act_id == exp_id {
            Ok(())
        } else {
            Err(format!(
                "at ({dx},{dy},{dz}): expected block '{expected}', found '{actual}'"
            ))
        }
    }

    pub fn run_command(&self, command: &str) -> i32 {
        self.runtime
            .dispatcher()
            .map_or(0, |d| d.perform_command(self.source.clone(), command))
    }

    pub fn assert_score(&self, holder: &str, objective: &str, expected: i32) -> Result<(), String> {
        let sb = self.runtime.scoreboard().inner.read().expect("sb lock");
        match sb.get_score(holder, objective) {
            Some(v) if v == expected => Ok(()),
            other => Err(format!(
                "score mismatch for {holder}/{objective}: expected {expected}, got {other:?}"
            )),
        }
    }

    pub fn assert_storage_exists(&self, id: &str, key: &str) -> Result<(), String> {
        let ident = Identifier::parse(id).map_err(|e| e.to_string())?;
        let tag = self.runtime.storage().get(&ident);
        if tag.contains_key(key) {
            Ok(())
        } else {
            Err(format!("storage '{id}' missing key '{key}'"))
        }
    }

    pub fn assert_true(&self, cond: bool, msg: &str) -> Result<(), String> {
        if cond { Ok(()) } else { Err(msg.to_string()) }
    }
}

/// Declarative GameTest case metadata and body.
#[derive(Clone, Copy)]
pub struct GameTestCase {
    pub name: &'static str,
    pub batch: &'static str,
    pub body: fn(&mut GameTestHelper) -> Result<(), String>,
}

/// Outcome of executing one GameTest case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameTestReport {
    pub name: &'static str,
    pub batch: &'static str,
    pub passed: bool,
    pub error: Option<String>,
}

/// Built-in M7 GameTest suite exercising commands, scores, NBT storage, and block edits.
pub fn builtin_m7_tests() -> Vec<GameTestCase> {
    vec![
        GameTestCase {
            name: "scoreboard_arithmetic_and_execute_store",
            batch: "m7_commands",
            body: |h| {
                h.run_command("scoreboard objectives add test_pts dummy");
                h.run_command("scoreboard players set alpha test_pts 7");
                h.run_command("scoreboard players set beta test_pts 5");
                h.run_command("scoreboard players operation alpha test_pts += beta test_pts");
                h.assert_score("alpha", "test_pts", 12)?;
                h.run_command(
                    "execute store result storage lux:gametest total int 2 run scoreboard players get alpha test_pts",
                );
                h.assert_storage_exists("lux:gametest", "total")
            },
        },
        GameTestCase {
            name: "execute_if_blocks_volume_check",
            batch: "m7_commands",
            body: |h| {
                let p1 = h.absolute_pos(0, 64, 0);
                let p2 = h.absolute_pos(2, 64, 0);
                let p3 = h.absolute_pos(0, 65, 0);
                h.set_block(0, 64, 0, "minecraft:stone")?;
                h.set_block(1, 64, 0, "minecraft:stone")?;
                h.set_block(2, 64, 0, "minecraft:stone")?;
                h.run_command(&format!(
                    "clone {} {} {} {} {} {} {} {} {}",
                    p1.x, p1.y, p1.z, p2.x, p2.y, p2.z, p3.x, p3.y, p3.z
                ));
                let res = h.run_command(&format!(
                    "execute if blocks {} {} {} {} {} {} {} {} {} all",
                    p1.x, p1.y, p1.z, p2.x, p2.y, p2.z, p3.x, p3.y, p3.z
                ));
                h.assert_true(
                    res > 0,
                    "expected execute if blocks to match cloned stone row",
                )?;
                h.assert_block_present(1, 65, 0, "minecraft:stone")
            },
        },
        GameTestCase {
            name: "gamerule_and_team_state",
            batch: "m7_commands",
            body: |h| {
                h.run_command("gamerule random_tick_speed 5");
                h.assert_true(
                    h.runtime.gamerules().get_int("random_tick_speed") == 5,
                    "random_tick_speed should be updated to 5",
                )?;
                h.run_command("team add red \"Red Team\"");
                h.run_command("team modify red color red");
                h.run_command("team join red PlayerOne");
                let sb = h.runtime.scoreboard().inner.read().expect("sb lock");
                h.assert_true(
                    sb.get_player_team("PlayerOne") == Some("red"),
                    "PlayerOne should belong to team 'red'",
                )
            },
        },
    ]
}

/// Runs a batch of `GameTestCase` items cleanly using the provided `CommandRuntime`.
pub fn run_tests(runtime: Arc<dyn CommandRuntime>, origin: BlockPos) -> Vec<GameTestReport> {
    builtin_m7_tests()
        .into_iter()
        .enumerate()
        .map(|(idx, tc)| {
            // Offset each test along X by 16 blocks so tests stay isolated spatially
            let test_origin = BlockPos::new(origin.x + (idx as i32) * 16, origin.y, origin.z);
            let mut helper = GameTestHelper::new(test_origin, Arc::clone(&runtime));
            match (tc.body)(&mut helper) {
                Ok(()) => GameTestReport {
                    name: tc.name,
                    batch: tc.batch,
                    passed: true,
                    error: None,
                },
                Err(err) => GameTestReport {
                    name: tc.name,
                    batch: tc.batch,
                    passed: false,
                    error: Some(err),
                },
            }
        })
        .collect()
}

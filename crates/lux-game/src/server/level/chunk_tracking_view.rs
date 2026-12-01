//! port: net.minecraft.server.level.ChunkTrackingView @26.3

use lux_core::ChunkPos;

/// Cylindrical chunk tracking view around `center` with radius `view_distance` (`03-play-join` §15.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkTrackingView {
    pub center: ChunkPos,
    pub view_distance: i32,
}

impl ChunkTrackingView {
    pub fn new(center: ChunkPos, view_distance: i32) -> Self {
        Self {
            center,
            view_distance: view_distance.clamp(2, 32),
        }
    }

    pub fn min_x(&self) -> i32 {
        self.center.x - self.view_distance - 1
    }

    pub fn max_x(&self) -> i32 {
        self.center.x + self.view_distance + 1
    }

    pub fn min_z(&self) -> i32 {
        self.center.z - self.view_distance - 1
    }

    pub fn max_z(&self) -> i32 {
        self.center.z + self.view_distance + 1
    }

    // port: net.minecraft.server.level.ChunkTrackingView#isInViewDistance(int,int,int,int,int) h=663411aa
    pub fn is_in_view_distance(
        center_x: i32,
        center_z: i32,
        view_distance: i32,
        x: i32,
        z: i32,
    ) -> bool {
        let dx = (x - center_x).abs().saturating_sub(2).max(0);
        let dz = (z - center_z).abs().saturating_sub(2).max(0);
        i64::from(dx) * i64::from(dx) + i64::from(dz) * i64::from(dz)
            < i64::from(view_distance) * i64::from(view_distance)
    }

    pub fn contains(&self, x: i32, z: i32) -> bool {
        Self::is_in_view_distance(self.center.x, self.center.z, self.view_distance, x, z)
    }

    pub fn for_each(&self, mut f: impl FnMut(ChunkPos)) {
        for x in self.min_x()..=self.max_x() {
            for z in self.min_z()..=self.max_z() {
                if self.contains(x, z) {
                    f(ChunkPos::new(x, z));
                }
            }
        }
    }

    /// Computes chunks entering and leaving between `prev` and `next` in vanilla scan order.
    // port: net.minecraft.server.level.ChunkTrackingView#difference h=a8b6221f
    pub fn difference(
        prev: Option<ChunkTrackingView>,
        next: Option<ChunkTrackingView>,
        mut on_enter: impl FnMut(ChunkPos),
        mut on_drop: impl FnMut(ChunkPos),
    ) {
        match (prev, next) {
            (None, None) => {}
            (None, Some(n)) => n.for_each(on_enter),
            (Some(p), None) => p.for_each(on_drop),
            (Some(p), Some(n)) if p == n => {}
            (Some(p), Some(n)) => {
                let intersects = p.min_x() <= n.max_x()
                    && p.max_x() >= n.min_x()
                    && p.min_z() <= n.max_z()
                    && p.max_z() >= n.min_z();
                if intersects {
                    let min_x = p.min_x().min(n.min_x());
                    let max_x = p.max_x().max(n.max_x());
                    let min_z = p.min_z().min(n.min_z());
                    let max_z = p.max_z().max(n.max_z());
                    for x in min_x..=max_x {
                        for z in min_z..=max_z {
                            let was = p.contains(x, z);
                            let now = n.contains(x, z);
                            if was != now {
                                if now {
                                    on_enter(ChunkPos::new(x, z));
                                } else {
                                    on_drop(ChunkPos::new(x, z));
                                }
                            }
                        }
                    }
                } else {
                    p.for_each(on_drop);
                    n.for_each(on_enter);
                }
            }
        }
    }
}

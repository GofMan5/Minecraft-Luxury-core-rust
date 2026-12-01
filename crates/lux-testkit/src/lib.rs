//! Test harness: in-process multi-core / sequential scenarios, Mojang session mock, and
//! transcript normalization.

pub mod golden;
pub mod mock_session;
pub mod normalize;
pub mod scenario;
pub mod vanilla;

pub use golden::ordered_packet_names;
pub use lux_client::{Auth, Behaviour, Bot, BotConfig, ClientWorld};
pub use lux_game::runtime::region::{RegionConfig, RegionCoord, ServerMetrics, ThreadingMode};
pub use lux_game::server::minecraft_server::ServerConfig;
pub use mock_session::MockSessionServer;
pub use normalize::{component_summary, normalize_transcript};
pub use scenario::{Scenario, ScenarioConfig};

//! port: net.minecraft.server.MinecraftServer @26.3

use std::net::SocketAddr;

use lux_core::chat::Component;
use lux_core::{GameProfile, GameType};
use lux_protocol::packets::common::ClientInformation;
use lux_protocol::packets::play::Difficulty;
use uuid::Uuid;

use crate::server::network::connection::{ConnRef, NetworkTick, ServerboundPacket, TaskQueue};
use crate::server::packs::vanilla_pack::VanillaPack;

/// What the game needs from `server.properties` (`DedicatedServerProperties`, M1 subset).
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub motd: String,
    pub max_players: i32,
    pub online_mode: bool,
    pub network_compression_threshold: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub accepts_transfers: bool,
    pub gamemode: GameType,
    pub difficulty: Difficulty,
    pub hide_online_players: bool,
    pub rate_limit: i32,
    pub operators: Vec<Uuid>,
}

// port: net.minecraft.server.network.CommonListenerCookie h=1e0863ed
#[derive(Debug, Clone)]
pub struct CommonListenerCookie {
    pub game_profile: GameProfile,
    pub latency: i32,
    pub client_information: ClientInformation,
    pub transferred: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerState {
    Starting,
    Running,
    Stopping,
    Stopped,
}

pub struct MinecraftServer {
    pub config: ServerConfig,
    pub pack: VanillaPack,
    pub state: ServerState,
    tasks: TaskQueue,
}

impl MinecraftServer {
    pub fn new(config: ServerConfig, pack: VanillaPack) -> Self {
        Self {
            config,
            pack,
            state: ServerState::Starting,
            tasks: TaskQueue::new(),
        }
    }

    /// Handle other threads post work through (`BlockableEventLoop#execute`).
    pub fn task_queue(&self) -> TaskQueue {
        self.tasks.clone()
    }

    pub fn execute(&self, task: impl FnOnce(&mut MinecraftServer) + Send + 'static) {
        self.tasks.execute(task);
    }

    // port: net.minecraft.server.MinecraftServer#runServer h=c13d0a15
    pub fn run_server(&mut self, _net: &mut dyn NetworkTick) {
        crate::todo_port!("MinecraftServer#runServer")
    }

    // port: net.minecraft.server.MinecraftServer#tickServer h=c1cabee3
    pub fn tick_server(&mut self, _net: &mut dyn NetworkTick, _have_time: &dyn Fn() -> bool) {
        crate::todo_port!("MinecraftServer#tickServer")
    }

    /// Login finished: create the configuration listener. Called from the inbound FIFO, so it
    /// runs before any configuration packet of the same connection.
    pub fn start_configuration(&mut self, _conn: ConnRef, _cookie: CommonListenerCookie) {
        crate::todo_port!("ServerConfigurationPacketListenerImpl#<init>")
    }

    /// `PlayerList#canPlayerLogin`, run on the main thread for the login listener.
    pub fn verify_login(
        &mut self,
        _profile: &GameProfile,
        _addr: SocketAddr,
    ) -> Result<(), Box<Component>> {
        crate::todo_port!("PlayerList#canPlayerLogin")
    }

    /// A configuration/play packet, in FIFO order (`PacketProcessor#processQueuedPackets`).
    pub fn handle_packet(
        &mut self,
        _conn: &ConnRef,
        _packet: ServerboundPacket,
        _received_millis: i64,
    ) {
        crate::todo_port!("PacketProcessor#processQueuedPackets")
    }

    /// `Connection#tick` → `PacketListener#tick` for one connection.
    pub fn tick_listener(&mut self, _conn: &ConnRef) {
        crate::todo_port!("Connection#tick")
    }

    /// `PacketListener#onDisconnect`, delivered through the FIFO.
    pub fn handle_disconnection(&mut self, _conn: &ConnRef, _reason: Component) {
        crate::todo_port!("ServerCommonPacketListenerImpl#onDisconnect")
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, ServerState::Starting | ServerState::Running)
    }

    // port: net.minecraft.server.MinecraftServer#halt h=f9bf9852
    pub fn halt(&mut self) {
        self.state = ServerState::Stopping;
    }
}

//! Standalone headless bot CLI (`lux-bot`).

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::Result;
use lux_client::{Bot, BotConfig};

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let addr: SocketAddr = args
        .get(1)
        .map_or("127.0.0.1:25565", String::as_str)
        .parse()?;
    let name = args.get(2).map_or("LuxBot", String::as_str);

    let mut bot = Bot::join(addr, BotConfig::offline(name)).await?;
    bot.pump_until(Duration::from_secs(10), |w| {
        w.start_waiting_chunks_seen && !w.chunks.is_empty()
    })
    .await?;

    println!(
        "Joined as {} (eid={}, pos={:?}, chunks={})",
        bot.profile.name,
        bot.world.player_id,
        bot.world.position,
        bot.world.chunks.len()
    );
    bot.disconnect().await;
    Ok(())
}

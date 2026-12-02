//! Tracing subscriber layer forwarding structured events into [`SharedLogBuffer`].

use std::fmt;
use std::fs::OpenOptions;
use std::path::Path;
use std::sync::Arc;

use lux_server::ui_bridge::{LogLevel, SharedLogBuffer, StdoutEcho};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

struct EventVisitor {
    message: String,
    fields: Vec<(String, String)>,
    log_target: Option<String>,
}

impl EventVisitor {
    fn new() -> Self {
        Self {
            message: String::new(),
            fields: Vec::new(),
            log_target: None,
        }
    }

    fn is_log_bridge_meta(name: &str) -> bool {
        matches!(
            name,
            "log.target" | "log.module_path" | "log.file" | "log.line"
        )
    }
}

impl Visit for EventVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        let name = field.name();
        if name == "message" {
            self.message = value.to_string();
        } else if name == "log.target" {
            self.log_target = Some(value.to_string());
        } else if !Self::is_log_bridge_meta(name) {
            self.fields.push((name.to_string(), value.to_string()));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let name = field.name();
        if Self::is_log_bridge_meta(name) {
            if name == "log.target" {
                self.log_target = Some(format!("{value:?}").trim_matches('"').to_string());
            }
            return;
        }
        let rendered = format!("{value:?}");
        if name == "message" {
            self.message = rendered;
        } else {
            self.fields.push((name.to_string(), rendered));
        }
    }
}

struct LogBusLayer {
    logs: Arc<SharedLogBuffer>,
}

impl<S: Subscriber> Layer<S> for LogBusLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let target = meta.target();
        let level = if target == "console" || target == "telemetry" {
            LogLevel::Console
        } else {
            match *meta.level() {
                Level::TRACE => LogLevel::Trace,
                Level::DEBUG => LogLevel::Debug,
                Level::INFO => LogLevel::Info,
                Level::WARN => LogLevel::Warn,
                Level::ERROR => LogLevel::Error,
            }
        };

        let mut visitor = EventVisitor::new();
        event.record(&mut visitor);

        let effective_target = if target == "log" {
            let bridged = visitor.log_target.as_deref().unwrap_or("");
            let is_ui_backend = bridged.starts_with("gpui_ce_")
                || bridged.starts_with("naga")
                || bridged.starts_with("accesskit")
                || visitor.message.contains("unable to get cursor position");
            if is_ui_backend
                && (matches!(level, LogLevel::Trace | LogLevel::Debug | LogLevel::Info)
                    || visitor.message.contains("unable to get cursor position"))
            {
                return;
            }
            if bridged.is_empty() { "log" } else { bridged }
        } else {
            target
        };

        let full_msg = if visitor.fields.is_empty() {
            visitor.message
        } else {
            let suffix: Vec<String> = visitor
                .fields
                .into_iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            if visitor.message.is_empty() {
                suffix.join(" ")
            } else {
                format!("{}  {}", visitor.message, suffix.join(" "))
            }
        };

        self.logs.push(level, effective_target, full_msg);
    }
}

pub fn init_log_bus(logs_dir: Option<&Path>, initial_echo: StdoutEcho) -> Arc<SharedLogBuffer> {
    let file = logs_dir.and_then(|ld| {
        std::fs::create_dir_all(ld).ok()?;
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(ld.join("latest.log"))
            .ok()
    });
    let buffer = SharedLogBuffer::new(file, initial_echo);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(LogBusLayer {
            logs: Arc::clone(&buffer),
        })
        .try_init();
    buffer
}

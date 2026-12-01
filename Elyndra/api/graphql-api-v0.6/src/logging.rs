//! Logs : console + fichier rotatif quotidien (dossier LOG_DIR).

use crate::config::Config;
use anyhow::Result;
use tracing_appender::{
    non_blocking::WorkerGuard,
    rolling::{RollingFileAppender, Rotation},
};
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

/// Le guard retourné doit rester en vie jusqu'à la fin du programme (flush du fichier).
pub fn init(cfg: &Config) -> Result<Option<WorkerGuard>> {
    let filter = EnvFilter::try_new(&cfg.log_level)
        .map_err(|e| anyhow::anyhow!("LOG_LEVEL invalide ({:?}) : {e}", cfg.log_level))?;
    let console = fmt::layer().with_target(false);

    let mut guard = None;
    let file_layer = if cfg.log_to_file {
        std::fs::create_dir_all(&cfg.log_dir)?;
        let appender = RollingFileAppender::builder()
            .rotation(Rotation::DAILY)
            .filename_prefix("graphql-api")
            .filename_suffix("log")
            .max_log_files(cfg.log_max_files.max(1))
            .build(&cfg.log_dir)?;
        let (writer, g) = tracing_appender::non_blocking(appender);
        guard = Some(g);
        Some(fmt::layer().with_ansi(false).with_target(false).with_writer(writer))
    } else {
        None
    };

    tracing_subscriber::registry()
        .with(filter)
        .with(console)
        .with(file_layer)
        .init();
    Ok(guard)
}

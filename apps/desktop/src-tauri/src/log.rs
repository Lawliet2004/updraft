//! A small log file in the data folder, for bug reports. It never holds tokens,
//! typed text or anything seen on the screen. It is never sent anywhere.

use std::{
    fs::{File, OpenOptions},
    io,
    path::Path,
    sync::Mutex,
};

use tracing::Level;
use tracing_subscriber::{EnvFilter, fmt::writer::MakeWriterExt};

pub const FILE: &str = "updraft.log";
const OLD_FILE: &str = "updraft.old.log";
const MAX_BYTES: u64 = 1 << 20;

pub fn start(dir: Option<&Path>) {
    // Only our own code can log more. Network libraries would write down what is
    // sent and received.
    let level = std::env::var("UPDRAFT_LOG").ok().and_then(|l| l.parse().ok());
    let filter = EnvFilter::new(format!("warn,updraft={}", level.unwrap_or(Level::INFO)));
    let log = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false);
    match dir.map(open) {
        Some(Ok(file)) => log.with_writer(io::stderr.and(Mutex::new(file))).init(),
        problem => {
            log.with_writer(io::stderr).init();
            if let Some(Err(e)) = problem {
                tracing::warn!("there is no log file: {e}");
            }
        }
    }
}

/// Starts a new file when the old one is large, and keeps one old file.
fn open(dir: &Path) -> io::Result<File> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        std::fs::rename(&path, dir.join(OLD_FILE))?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Where a panic happened, without its message. A message can quote the text
/// that the code was working on, and that text may be private.
pub fn panicked(info: &std::panic::PanicHookInfo<'_>) {
    let thread = std::thread::current();
    let place = info.location().map(ToString::to_string).unwrap_or_default();
    tracing::error!(target: "updraft", "a part crashed at {place} in {:?}", thread.name());
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn the_file_stays_small() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..3 {
            let mut file = open(dir.path()).unwrap();
            file.write_all(&vec![b'x'; 700_000]).unwrap();
        }
        let size = |name| std::fs::metadata(dir.path().join(name)).unwrap().len();
        assert_eq!((size(OLD_FILE), size(FILE)), (1_400_000, 700_000));
    }
}

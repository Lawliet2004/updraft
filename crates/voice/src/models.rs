//! Which speech models there are, and how they get onto this computer. Nothing
//! is downloaded before the user asks for it.

use std::{
    fs::File,
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use futures_util::StreamExt;
use reqwest::{StatusCode, header};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    VoiceError,
    engine::{Kind, StopWord},
    speak,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    /// Codes from the settings.
    pub languages: &'static [&'static str],
    pub kind: Kind,
    pub license: &'static str,
    url: &'static str,
    sha256: &'static str,
    pub bytes: u64,
    /// What is taken out of the archive. Everything else in it is ignored.
    files: &'static [&'static str],
}

const RELEASES: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/";

const DETECTOR: Model = Model {
    id: "silero-vad-5",
    name: "Silero VAD 5",
    languages: &[],
    kind: Kind::Whole,
    license: "MIT",
    url: "asr-models/silero_vad_v5.onnx",
    sha256: "6b99cbfd39246b6706f98ec13c7c50c6b299181f2474fa05cbc8046acc274396",
    bytes: 2_313_101,
    files: &[],
};

const STOP_WORD: Model = Model {
    id: "stop-word",
    name: "Stop word",
    languages: &[],
    kind: Kind::Whole,
    license: "Apache 2.0",
    url: "kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2",
    sha256: "f170013b4716e41b62b9bfd809687c207cef798ef9bc6534d524e17af9b6561a",
    bytes: 17_626_723,
    files: &StopWord::FILES,
};

/// Reads replies out.
const REPLIES: Model = Model {
    id: "supertonic-3",
    name: "Supertonic 3",
    languages: &["en", "hi", "auto"],
    kind: Kind::Whole,
    license: "OpenRAIL-M",
    url: "tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2",
    sha256: "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427",
    bytes: 128_774_318,
    files: &speak::FILES,
};

pub const MODELS: &[Model] = &[
    Model {
        id: "nemotron-3.5-160ms",
        name: "Nemotron 3.5 Streaming",
        languages: &["en", "hi", "auto"],
        kind: Kind::Streaming,
        license: "OpenMDW 1.1",
        url: "asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11.tar.bz2",
        sha256: "a81909a1780d84cff16d73c15e13e67d9d81d8839faf14870d507d8499f7a61a",
        bytes: 475_273_363,
        files: &["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"],
    },
    Model {
        id: "omnilingual-300m",
        name: "Omnilingual ASR 300M",
        languages: &["bn"],
        kind: Kind::Whole,
        license: "Apache 2.0",
        url: "asr-models/sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-v2-int8-2026-02-05.tar.bz2",
        sha256: "951b32409aade32bd525310bb39e9666773ba3fc611a39e817f620936d76c631",
        bytes: 292_313_120,
        files: &["model.int8.onnx", "tokens.txt"],
    },
];

pub fn for_language(language: &str) -> &'static Model {
    MODELS.iter().find(|m| m.languages.contains(&language)).unwrap_or(&MODELS[0])
}

/// The voice that reads replies out. There is none for Bengali.
pub fn replies_for(language: &str) -> Option<&'static Model> {
    REPLIES.languages.contains(&language).then_some(&REPLIES)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
}

/// The folder that the models are kept in.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    base: String,
}

fn failed(e: impl ToString) -> VoiceError {
    VoiceError::Download(e.to_string())
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_owned(), base: RELEASES.into() }
    }

    pub fn folder(&self, model: &Model) -> PathBuf {
        self.dir.join(model.id)
    }

    pub fn detector(&self) -> PathBuf {
        self.dir.join("silero_vad_v5.onnx")
    }

    pub fn stop_word(&self) -> PathBuf {
        self.folder(&STOP_WORD)
    }

    /// Files only get their final name after they were checked.
    pub fn is_ready(&self, model: &Model) -> bool {
        self.detector().is_file() && self.stop_word().is_dir() && self.folder(model).is_dir()
    }

    pub fn has_replies(&self, model: &Model) -> bool {
        self.folder(model).is_dir()
    }

    pub fn remove(&self, model: &Model) -> std::io::Result<()> {
        match std::fs::remove_dir_all(self.folder(model)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Continues where an earlier try stopped. Dropping the future stops it.
    /// The progress counts all models that are still missing.
    pub async fn download(
        &self,
        models: &[&'static Model],
        progress: impl Fn(Progress),
    ) -> Result<(), VoiceError> {
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        if !self.detector().is_file() {
            let file = self.fetch(&DETECTOR, &|_| {}).await?;
            std::fs::rename(file, self.detector()).map_err(failed)?;
        }
        // The small ones first. Only the big one is worth a progress bar.
        self.install(&STOP_WORD, &|_| {}).await?;
        let missing = || models.iter().filter(|m| !self.folder(m).is_dir());
        let (total, mut before) = (missing().map(|m| m.bytes).sum(), 0);
        for model in missing().copied().collect::<Vec<_>>() {
            self.install(model, &|p| progress(Progress { done: before + p.done, total })).await?;
            before += model.bytes;
        }
        Ok(())
    }

    async fn install(
        &self,
        model: &'static Model,
        progress: &impl Fn(Progress),
    ) -> Result<(), VoiceError> {
        if self.folder(model).is_dir() {
            return Ok(());
        }
        let archive = self.fetch(model, progress).await?;
        let (new, folder) = (self.dir.join(format!("{}.new", model.id)), self.folder(model));
        tokio::task::spawn_blocking(move || {
            unpack(&archive, &new, model.files)?;
            std::fs::rename(&new, &folder)?;
            std::fs::remove_file(&archive)
        })
        .await
        .map_err(failed)?
        .map_err(|e| failed(format!("could not unpack it: {e}")))
    }

    /// Tries again for as long as every try gets a little further.
    async fn fetch(
        &self,
        model: &Model,
        progress: &impl Fn(Progress),
    ) -> Result<PathBuf, VoiceError> {
        let part = self.dir.join(format!("{}.part", model.id));
        let size = || std::fs::metadata(&part).map_or(0, |m| m.len());
        loop {
            let before = size();
            match self.fetch_once(model, progress).await {
                Err(e) if size() > before => tracing::info!("the download goes on after: {e}"),
                result => return result,
            }
        }
    }

    async fn fetch_once(
        &self,
        model: &Model,
        progress: &impl Fn(Progress),
    ) -> Result<PathBuf, VoiceError> {
        let path = self.dir.join(format!("{}.part", model.id));
        let old = path.clone();
        // Reading 475 MB takes a moment, so not on this thread.
        let (mut hash, mut done) = tokio::task::spawn_blocking(move || so_far(&old))
            .await
            .map_err(failed)?
            .map_err(failed)?;
        if done > model.bytes {
            (hash, done) = (Sha256::new(), 0);
        }
        if done < model.bytes {
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(20))
                .read_timeout(Duration::from_secs(20))
                .build()
                .map_err(failed)?;
            let mut request = client.get(format!("{}{}", self.base, model.url));
            if done > 0 {
                request = request.header(header::RANGE, format!("bytes={done}-"));
            }
            let response = request.send().await.map_err(network)?;
            let response = response.error_for_status().map_err(network)?;
            let mut file = File::options();
            if response.status() == StatusCode::PARTIAL_CONTENT {
                file.append(true);
            } else {
                (hash, done) = (Sha256::new(), 0);
                file.write(true).truncate(true);
            }
            let mut file = file.create(true).open(&path).map_err(failed)?;
            let mut body = response.bytes_stream();
            while let Some(bytes) = body.next().await {
                let bytes = bytes.map_err(network)?;
                file.write_all(&bytes).map_err(failed)?;
                hash.update(&bytes);
                done += bytes.len() as u64;
                if done > model.bytes {
                    break;
                }
                progress(Progress { done, total: model.bytes });
            }
            file.sync_all().map_err(failed)?;
        }
        if done < model.bytes {
            return Err(failed("the connection was lost. Try again to continue"));
        }
        let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if got != model.sha256 {
            std::fs::remove_file(&path).map_err(failed)?;
            return Err(failed("the file was not the expected one, so it was deleted"));
        }
        Ok(path)
    }
}

/// Without the address, which may hold a signature after a redirect.
fn network(e: reqwest::Error) -> VoiceError {
    failed(e.without_url())
}

fn so_far(path: &Path) -> std::io::Result<(Sha256, u64)> {
    let (mut hash, mut done) = (Sha256::new(), 0);
    let mut file = match File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((hash, 0)),
        file => file?,
    };
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok((hash, done)),
            n => {
                hash.update(&buffer[..n]);
                done += n as u64;
            }
        }
    }
}

/// Takes only the listed files. The names in the archive never become a path.
fn unpack(archive: &Path, to: &Path, files: &[&str]) -> std::io::Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::create_dir_all(to)?;
    let mut left = files.to_vec();
    let archive = bzip2::read::BzDecoder::new(BufReader::new(File::open(archive)?));
    for entry in tar::Archive::new(archive).entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        // "folder/file", nothing deeper.
        let inside = path.components().count() == 2;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_owned();
        if inside
            && entry.header().entry_type().is_file()
            && let Some(at) = left.iter().position(|f| *f == name)
        {
            let mut file = File::create(to.join(left.swap_remove(at)))?;
            std::io::copy(&mut entry, &mut file)?;
            file.sync_all()?;
        }
        if left.is_empty() {
            return Ok(());
        }
    }
    Err(std::io::Error::other(format!("{} is missing", left.join(", "))))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        let mut tar = tar::Builder::new(bz);
        for (name, bytes) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            // Set directly, because the library refuses "..".
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            tar.append(&header, *bytes).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn model(bytes: &[u8]) -> &'static Model {
        let sha: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
        Box::leak(Box::new(Model {
            id: "test",
            url: "model",
            sha256: sha.leak(),
            bytes: bytes.len() as u64,
            files: &["tokens.txt"],
            ..MODELS[0].clone()
        }))
    }

    /// Serves `bytes`, but breaks off after `cut` bytes the first time.
    async fn serve(bytes: Vec<u8>, cut: usize) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            let count = AtomicUsize::new(0);
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut head = vec![0; 4096];
                let n = socket.read(&mut head).await.unwrap();
                let head = String::from_utf8_lossy(&head[..n]).to_lowercase();
                let range = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .map(|r| r.trim_end_matches('-').parse::<usize>().unwrap());
                log.lock().unwrap().push(format!("{range:?}"));
                let from = range.unwrap_or(0);
                let status = if range.is_some() { "206 Partial Content" } else { "200 OK" };
                let rest = &bytes[from..];
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    rest.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                let end = if count.fetch_add(1, Ordering::SeqCst) == 0 {
                    cut.min(rest.len())
                } else {
                    rest.len()
                };
                socket.write_all(&rest[..end]).await.unwrap();
            }
        });
        (base, seen)
    }

    fn store(dir: &Path, base: String) -> Store {
        let store = Store { dir: dir.to_owned(), base };
        std::fs::write(store.detector(), "x").unwrap();
        std::fs::create_dir(store.stop_word()).unwrap();
        store
    }

    #[tokio::test]
    async fn continues_a_broken_download_and_takes_only_known_files() {
        let bytes = archive(&[
            ("m/evil.sh", b"no"),
            ("../tokens.txt", b"escaped"),
            ("m/deep/tokens.txt", b"wrong"),
            ("m/tokens.txt", b"right"),
        ]);
        let model = model(&bytes);
        let (base, seen) = serve(bytes, 100).await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), base);
        assert!(!store.is_ready(model));
        store.download(&[model], |_| {}).await.unwrap();
        assert_eq!(*seen.lock().unwrap(), ["None", "Some(100)"]);
        assert!(store.is_ready(model));
        // "../tokens.txt" has two parts as well, but stays in the folder.
        let files: Vec<_> = std::fs::read_dir(store.folder(model))
            .unwrap()
            .map(|f| f.unwrap().file_name())
            .collect();
        assert_eq!(files, ["tokens.txt"]);
        assert!(!dir.path().parent().unwrap().join("tokens.txt").exists());
        assert!(!dir.path().join("test.part").exists());
        store.remove(model).unwrap();
        assert!(!store.is_ready(model));
    }

    #[tokio::test]
    async fn gives_up_when_nothing_arrives() {
        let bytes = archive(&[("m/tokens.txt", b"right")]);
        let model = model(&bytes);
        let (base, seen) = serve(bytes, 0).await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), base);
        assert!(store.download(&[model], |_| {}).await.is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refuses_a_changed_file() {
        let good = archive(&[("m/tokens.txt", b"right")]);
        let model = model(&good);
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        let (base, _) = serve(bad, usize::MAX).await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), base);
        let e = store.download(&[model], |_| {}).await.unwrap_err();
        assert!(e.to_string().contains("not the expected one"), "{e}");
        assert!(!store.is_ready(model) && !dir.path().join("test.part").exists());
    }

    #[test]
    fn every_language_in_the_settings_has_a_model() {
        for (language, id) in
            [("en", "nemotron"), ("hi", "nemotron"), ("bn", "omni"), ("auto", "nemotron")]
        {
            assert!(for_language(language).id.starts_with(id));
        }
    }
}

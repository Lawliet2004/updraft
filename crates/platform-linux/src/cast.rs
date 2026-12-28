//! Pictures of the screen through PipeWire. The stream is paused except for the
//! moment of one picture, which stays in memory. (The portal's own screenshot
//! function writes files, so it is not used.)

use std::{cell::RefCell, os::fd::OwnedFd as StdFd, rc::Rc, sync::mpsc, time::Duration};

use pipewire as pw;
use pw::spa::{
    self,
    param::{
        ParamType,
        format::{FormatProperties, MediaSubtype, MediaType},
        video::{VideoFormat, VideoInfoRaw},
    },
    pod::{Pod, Value, object, property, serialize::PodSerializer},
    utils::{Direction, Fraction, Rectangle, SpaTypes},
};
use updraft_core::Rect;
use updraft_platform::{Frame, PlatformError};
use zbus::OwnedFd;

use crate::{bus::os, portal::Stream};

const LIMIT: Duration = Duration::from_secs(3);

/// One monitor as RGB, in its own pixels.
#[derive(Clone)]
struct Picture {
    area: Rect,
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

enum Ask {
    Picture { stream: usize, answer: mpsc::SyncSender<Picture> },
    End,
}

pub(crate) struct Cast {
    streams: Vec<Stream>,
    ask: pw::channel::Sender<Ask>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Cast {
    pub fn start(fd: OwnedFd, streams: Vec<Stream>) -> Result<Self, PlatformError> {
        let (ask, asked) = pw::channel::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let all = streams.clone();
        let thread = std::thread::Builder::new()
            .name("updraft-pictures".into())
            .spawn(move || {
                if let Err(e) = run(fd.into(), &all, asked, &ready) {
                    let _ = ready.send(Err(os(e)));
                }
            })
            .map_err(os)?;
        let cast = Self { streams, ask, thread: Some(thread) };
        started.recv_timeout(LIMIT).map_err(|_| os("the screen pictures did not start"))??;
        Ok(cast)
    }

    /// Still the same monitors, and still running.
    pub fn fits(&self, streams: &[Stream]) -> bool {
        self.streams == streams && self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// `None` is the whole desktop.
    pub fn frame(&self, area: Option<Rect>) -> Result<Frame, PlatformError> {
        let hit = |s: &Stream| area.is_none_or(|a| s.area.intersection(a).is_some());
        let mut pictures = Vec::new();
        for (stream, _) in self.streams.iter().enumerate().filter(|(_, s)| hit(s)) {
            let (answer, picture) = mpsc::sync_channel(1);
            if self.ask.send(Ask::Picture { stream, answer }).is_err() {
                return Err(os("the screen pictures stopped"));
            }
            pictures.push(picture.recv_timeout(LIMIT).map_err(|_| os("no picture arrived"))?);
        }
        join(&pictures, area)
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        if self.ask.send(Ask::End).is_ok()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

/// Cuts the wanted area out of the pictures of one or more monitors.
fn join(pictures: &[Picture], area: Option<Rect>) -> Result<Frame, PlatformError> {
    let all = pictures.iter().map(|p| p.area).reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
    });
    let all = all.ok_or_else(|| os("that place is on no monitor"))?;
    let area = area.map_or(Some(all), |a| a.intersection(all));
    let area = area.ok_or_else(|| os("that place is on no monitor"))?;
    // One monitor keeps its real pixels. Several can have different ones, so
    // they are joined at the size that the desktop counts in.
    let scale = match pictures {
        [one] => f64::from(one.width) / f64::from(one.area.w),
        _ => 1.0,
    };
    let size = |v: i32| (f64::from(v) * scale).round().max(1.0) as u32;
    let (width, height) = (size(area.w), size(area.h));
    let mut rgb = vec![0; (width * height * 3) as usize];
    for (row, line) in rgb.chunks_exact_mut((width * 3) as usize).enumerate() {
        let y = f64::from(area.y) + (row as f64 + 0.5) / scale;
        for p in pictures {
            let across = f64::from(p.width) / f64::from(p.area.w);
            let source_y =
                ((y - f64::from(p.area.y)) * f64::from(p.height) / f64::from(p.area.h)).floor();
            if source_y < 0.0 || source_y >= f64::from(p.height) {
                continue;
            }
            let start = source_y as usize * p.width as usize * 3;
            let from = &p.rgb[start..start + p.width as usize * 3];
            for (column, pixel) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let x = f64::from(area.x) + (column as f64 + 0.5) / scale;
                let x = ((x - f64::from(p.area.x)) * across).floor();
                if x >= 0.0 && x < f64::from(p.width) {
                    let x = x as usize * 3;
                    pixel.copy_from_slice(&from[x..x + 3]);
                }
            }
        }
    }
    Ok(Frame { area, width, height, rgb })
}

#[derive(Default)]
struct Slot {
    format: VideoInfoRaw,
    wanted: Option<mpsc::SyncSender<Picture>>,
}

fn run(
    fd: StdFd,
    streams: &[Stream],
    asked: pw::channel::Receiver<Ask>,
    ready: &mpsc::SyncSender<Result<(), PlatformError>>,
) -> Result<(), pw::Error> {
    pw::init();
    let main = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main, None)?;
    let core = context.connect_fd_rc(fd, None)?;
    let mut open = Vec::new();
    for s in streams {
        let slot = Rc::new(RefCell::new(Slot::default()));
        let stream = pw::stream::StreamRc::new(
            core.clone(),
            "updraft",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )?;
        let (format, taker, area) = (slot.clone(), slot.clone(), s.area);
        let listener = stream
            .add_local_listener::<()>()
            .param_changed(move |_, (), id, param| {
                if let Some(param) = param.filter(|_| id == ParamType::Format.as_raw())
                    && format.borrow_mut().format.parse(param).is_err()
                {
                    tracing::warn!("a picture format was not understood");
                }
            })
            .process(move |stream, ()| {
                let Some(mut buffer) = stream.dequeue_buffer() else { return };
                let mut slot = taker.borrow_mut();
                if let Some(picture) = copy(&mut buffer, &slot.format, area)
                    && let Some(answer) = slot.wanted.take()
                {
                    let _ = answer.send(picture);
                    drop(slot);
                    if let Err(e) = stream.set_active(false) {
                        tracing::warn!("the screen stream was not paused: {e}");
                    }
                }
            })
            .register()?;
        let format = wanted_format();
        let mut params = [Pod::from_bytes(&format).ok_or(pw::Error::CreationFailed)?];
        stream.connect(
            Direction::Input,
            Some(s.node),
            pw::stream::StreamFlags::AUTOCONNECT
                | pw::stream::StreamFlags::MAP_BUFFERS
                | pw::stream::StreamFlags::INACTIVE,
            &mut params,
        )?;
        open.push((stream, slot, listener));
    }
    let quit = main.clone();
    let _asked = asked.attach(main.loop_(), move |ask| match ask {
        Ask::Picture { stream, answer } => {
            let (stream, slot, _) = &open[stream];
            slot.borrow_mut().wanted = Some(answer);
            if let Err(e) = stream.set_active(true) {
                tracing::warn!("the screen stream did not start: {e}");
            }
        }
        Ask::End => quit.quit(),
    });
    let _ = ready.send(Ok(()));
    main.run();
    Ok(())
}

fn copy(buffer: &mut pw::buffer::Buffer<'_>, format: &VideoInfoRaw, area: Rect) -> Option<Picture> {
    let data = buffer.datas_mut().first_mut()?;
    let (size, offset, stride) =
        (data.chunk().size(), data.chunk().offset() as usize, data.chunk().stride());
    // KWin sends empty buffers when only the pointer moved.
    if size == 0 || data.chunk().flags().contains(spa::buffer::ChunkFlags::CORRUPTED) {
        return None;
    }
    let (width, height) = (format.size().width, format.size().height);
    let [r, g, b] = match format.format() {
        VideoFormat::BGRx | VideoFormat::BGRA => [2, 1, 0],
        VideoFormat::RGBx | VideoFormat::RGBA => [0, 1, 2],
        _ => return None,
    };
    let stride = usize::try_from(stride).ok().filter(|s| *s >= width as usize * 4)?;
    let bytes = data.data()?.get(offset..)?;
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for row in 0..height as usize {
        let line = bytes.get(row * stride..row * stride + width as usize * 4)?;
        for p in line.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[p[r], p[g], p[b]]);
        }
    }
    Some(Picture { area, width, height, rgb })
}

/// Without a `modifier`, so that ordinary memory is used and no graphics card.
fn wanted_format() -> Vec<u8> {
    let object = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width: 1920, height: 1080 },
            Rectangle { width: 1, height: 1 },
            Rectangle { width: 16384, height: 16384 }
        ),
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 0, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: 240, denom: 1 }
        ),
    );
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .map(|(c, _)| c.into_inner())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pixel holds its own position.
    fn monitor(area: Rect, scale: u32) -> Picture {
        let (width, height) = (area.w as u32 * scale, area.h as u32 * scale);
        let rgb = (0..height).flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, 7]));
        Picture { area, width, height, rgb: rgb.collect() }
    }

    #[test]
    fn one_monitor_keeps_its_real_pixels() {
        let p = monitor(Rect::new(10, 0, 20, 10), 2);
        let f = join(&[p], Some(Rect::new(15, 5, 4, 100))).unwrap();
        assert_eq!((f.area, f.width, f.height), (Rect::new(15, 5, 4, 5), 8, 10));
        assert_eq!(f.rgb[..6], [10, 10, 7, 11, 10, 7]);
    }

    #[test]
    fn two_monitors_become_one_picture() {
        let both = [monitor(Rect::new(0, 0, 4, 4), 1), monitor(Rect::new(4, 0, 4, 4), 2)];
        let f = join(&both, None).unwrap();
        assert_eq!((f.width, f.height), (8, 4));
        let at = |x: usize, y: usize| &f.rgb[(y * 8 + x) * 3..][..3];
        assert_eq!(at(3, 1), [3, 1, 7]);
        assert_eq!(at(4, 1), [1, 3, 7], "the second one has two pixels for each");
        assert!(join(&both, Some(Rect::new(50, 50, 5, 5))).is_err());
    }
}

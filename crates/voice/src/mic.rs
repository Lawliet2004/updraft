//! The microphone. It is only open while the app is listening.

use cpal::{
    ErrorKind, FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use sherpa_onnx::LinearResampler;

use crate::{
    RATE, VoiceError,
    voice::{Listening, Sound, Source},
};

/// The system's microphones, by name.
pub fn microphones() -> Vec<String> {
    #[cfg(target_os = "linux")]
    if let Some(names) = crate::pipewire::microphones() {
        return sorted(names);
    }
    let names = cpal::default_host()
        .input_devices()
        .map(|all| all.filter_map(|d| Some(d.description().ok()?.name().to_owned())).collect())
        .unwrap_or_default();
    sorted(names)
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names.dedup();
    names
}

/// `None` is the microphone that the system uses.
pub struct Microphone(pub Option<String>);

fn failed(e: impl ToString) -> VoiceError {
    VoiceError::Microphone(e.to_string())
}

impl Source for Microphone {
    #[cfg(target_os = "linux")]
    fn open(&self, filter: bool, to: Sound) -> Result<Listening, VoiceError> {
        use crate::pipewire::{Capture, microphones};
        let name = self.0.as_deref();
        if filter {
            match Capture::open(name, true, to.clone()) {
                Ok(open) => return Ok(Listening::new(true, open)),
                Err(e) => tracing::info!("the microphone hears this computer: {e}"),
            }
        }
        match Capture::open(name, false, to.clone()) {
            Ok(open) => Ok(Listening::new(false, open)),
            Err(e) if microphones().is_some() => Err(e),
            // A system without PipeWire.
            Err(_) => self.open_plain(to),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn open(&self, _: bool, to: Sound) -> Result<Listening, VoiceError> {
        self.open_plain(to)
    }
}

impl Microphone {
    fn open_plain(&self, to: Sound) -> Result<Listening, VoiceError> {
        let host = cpal::default_host();
        let device = match &self.0 {
            None => host.default_input_device(),
            Some(name) => host
                .input_devices()
                .map_err(failed)?
                .find(|d| d.description().is_ok_and(|d| d.name() == name)),
        }
        .ok_or_else(|| {
            failed(match &self.0 {
                None => "none was found".to_owned(),
                Some(name) => format!("\"{name}\" is not connected"),
            })
        })?;
        let config = device.default_input_config().map_err(explain)?;
        let stream = match config.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, to),
            SampleFormat::I16 => build::<i16>(&device, config, to),
            SampleFormat::I32 => build::<i32>(&device, config, to),
            SampleFormat::U8 => build::<u8>(&device, config, to),
            SampleFormat::U16 => build::<u16>(&device, config, to),
            other => Err(failed(format!("the sound format {other} is not supported"))),
        }?;
        stream.play().map_err(explain)?;
        Ok(Listening::new(false, stream))
    }
}

fn explain(e: cpal::Error) -> VoiceError {
    match e.kind() {
        ErrorKind::PermissionDenied => failed(
            "this app may not use it. Allow it in the system's privacy settings, under Microphone",
        ),
        _ => failed(e),
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    to: Sound,
) -> Result<cpal::Stream, VoiceError>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let (rate, channels) = (config.sample_rate(), usize::from(config.channels()));
    let convert = if rate == RATE {
        None
    } else {
        Some(
            LinearResampler::create(rate as i32, RATE as i32)
                .ok_or_else(|| failed(format!("{rate} samples per second are not supported")))?,
        )
    };
    let on_error = {
        let to = to.clone();
        move |e: cpal::Error| match e.kind() {
            // The sound goes on.
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => {
                tracing::debug!("microphone: {e}");
            }
            _ => to.failed(explain(e)),
        }
    };
    device
        .build_input_stream(
            config.into(),
            move |data: &[T], _: &_| {
                let mono: Vec<f32> = data
                    .chunks_exact(channels)
                    .map(|f| f.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32)
                    .collect();
                to.send(match &convert {
                    Some(convert) => convert.resample(&mono, false),
                    None => mono,
                });
            },
            on_error,
            None,
        )
        .map_err(explain)
}

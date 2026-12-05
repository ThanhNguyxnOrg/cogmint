use crate::error::{AppError, AppResult};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use serde::Deserialize;
use std::future::{poll_fn, Future};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const RECORDING_LIMIT: Duration = Duration::from_secs(60);
const TRANSCRIPTION_LIMIT: Duration = Duration::from_secs(180);
const WHISPER_LANGUAGES: &str = concat!(
    "auto en zh de es ru ko fr ja pt tr pl ca nl ar sv it id hi fi vi he uk el ms cs ro da hu ",
    "ta no th ur hr bg lt la mi ml cy sk te fa lv bn sr az sl kn et mk br eu is hy ne mn bs ",
    "kk sq sw gl mr pa si km sn yo so af oc ka be tg sd gu am yi lo uz fo ht ps tk nn mt sa ",
    "lb my bo tl mg as tt haw ln ha ba jw su yue",
);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationSettings {
    binary_path: PathBuf,
    model_path: PathBuf,
    language: String,
}

impl DictationSettings {
    fn validate(&self) -> AppResult<()> {
        if !local_file(&self.binary_path) {
            return Err(AppError::NotFound(
                "Choose an installed whisper-cli executable in Settings → Dictation.".into(),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if self.binary_path.metadata()?.permissions().mode() & 0o111 == 0 {
                return Err(AppError::InvalidInput(
                    "The selected whisper-cli file is not executable.".into(),
                ));
            }
        }
        if !local_file(&self.model_path) {
            return Err(AppError::NotFound(
                "Choose a downloaded Whisper model file in Settings → Dictation.".into(),
            ));
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::Globalization::{GetACP, CP_UTF8};
            // GetACP takes no arguments and returns the system ANSI code page.
            if !cli_model_path_supported(&self.model_path, unsafe { GetACP() } == CP_UTF8) {
                return Err(AppError::InvalidInput(
                    "whisper-cli cannot reliably open this model path on the current Windows code page. Move the model to a path with only ASCII characters.".into(),
                ));
            }
        }
        if !WHISPER_LANGUAGES
            .split_ascii_whitespace()
            .any(|code| code == self.language)
        {
            return Err(AppError::InvalidInput(
                "Use a Whisper language code (such as en or vi), or auto.".into(),
            ));
        }
        Ok(())
    }
}

fn local_file(path: &Path) -> bool {
    path.is_absolute() && path.is_file()
}

#[cfg(any(windows, test))]
fn cli_model_path_supported(path: &Path, utf8_code_page: bool) -> bool {
    path.to_str()
        .is_some_and(|path| utf8_code_page || path.is_ascii())
}

#[derive(Default)]
pub struct Recorder {
    recording: Mutex<Option<Recording>>,
    inference: Mutex<Inference>,
}

#[derive(Default)]
struct Inference {
    child: Option<Child>,
    shutting_down: bool,
}

struct RunningInference<'a>(&'a Mutex<Inference>);

impl RunningInference<'_> {
    async fn wait(&self) -> std::io::Result<ExitStatus> {
        poll_fn(|cx| {
            let mut state = self.0.lock().expect("inference lock poisoned");
            let child = state
                .child
                .as_mut()
                .expect("inference child was registered");
            // Tokio's wait is cancel-safe; don't hold the mutex between polls.
            let mut wait = pin!(child.wait());
            wait.as_mut().poll(cx)
        })
        .await
    }
}

impl Drop for RunningInference<'_> {
    fn drop(&mut self) {
        self.0.lock().expect("inference lock poisoned").child.take();
    }
}

struct Recording {
    settings: DictationSettings,
    stop: mpsc::Sender<()>,
    worker: JoinHandle<CapturedAudio>,
}

#[derive(Default)]
struct CapturedAudio {
    sample_rate: u32,
    samples: Vec<i16>,
    stream_error: Option<String>,
}

impl Recorder {
    fn start(&self, settings: DictationSettings) -> AppResult<()> {
        let mut active = self
            .recording
            .lock()
            .expect("dictation recorder lock poisoned");
        if active.is_some() {
            return Err(AppError::InvalidInput(
                "Dictation is already recording.".into(),
            ));
        }
        settings.validate()?;
        let (ready, startup) = mpsc::sync_channel(1);
        let (stop, finish) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("dictation-mic".into())
            .spawn(move || {
                let (stream, audio) = match open_microphone() {
                    Ok(capture) => capture,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return CapturedAudio::default();
                    }
                };
                if ready.send(Ok(())).is_ok() {
                    let _ = finish.recv_timeout(RECORDING_LIMIT);
                }
                drop(stream);
                let mut captured = audio.lock().expect("dictation audio lock poisoned");
                std::mem::take(&mut *captured)
            })?;
        startup.recv().map_err(worker_error)??;
        *active = Some(Recording {
            settings,
            stop,
            worker,
        });
        Ok(())
    }

    fn take(&self) -> Option<Recording> {
        self.recording
            .lock()
            .expect("dictation recorder lock poisoned")
            .take()
    }

    fn spawn_inference(
        &self,
        mut command: Command,
    ) -> AppResult<(RunningInference<'_>, ChildStdin, ChildStdout)> {
        let mut state = self.inference.lock().expect("inference lock poisoned");
        if state.shutting_down || state.child.is_some() {
            return Err(AppError::InvalidInput(
                "Dictation is busy or shutting down.".into(),
            ));
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| AppError::External(format!("Could not start whisper-cli: {error}")))?;
        let stdin = child.stdin.take().expect("whisper stdin was piped");
        let stdout = child.stdout.take().expect("whisper stdout was piped");
        state.child = Some(child);
        Ok((RunningInference(&self.inference), stdin, stdout))
    }

    pub fn shutdown(&self) {
        let mut state = self.inference.lock().expect("inference lock poisoned");
        state.shutting_down = true;
        if let Some(child) = state.child.as_mut() {
            let _ = child.start_kill();
        }
    }
}

impl Recording {
    fn finish(self) -> AppResult<(DictationSettings, CapturedAudio)> {
        let _ = self.stop.send(());
        let audio = self.worker.join().map_err(|_| worker_error("panic"))?;
        Ok((self.settings, audio))
    }
}

fn worker_error(error: impl std::fmt::Display) -> AppError {
    AppError::External(format!("Dictation worker stopped unexpectedly: {error}"))
}

fn mic_error(error: impl std::fmt::Display) -> AppError {
    AppError::External(format!(
        "Could not record from the default microphone. Check device and microphone permissions: {error}"
    ))
}

fn open_microphone() -> AppResult<(cpal::Stream, Arc<Mutex<CapturedAudio>>)> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| mic_error("no default input device"))?;
    let config = device.default_input_config().map_err(mic_error)?;
    let audio = Arc::new(Mutex::new(CapturedAudio {
        sample_rate: config.sample_rate(),
        samples: Vec::with_capacity(
            config.sample_rate() as usize * RECORDING_LIMIT.as_secs() as usize,
        ),
        stream_error: None,
    }));
    macro_rules! input_stream {
        ($format:ty) => {
            build_input_stream::<$format>(&device, &config.config(), Arc::clone(&audio))
        };
    }
    let stream = match config.sample_format() {
        SampleFormat::I8 => input_stream!(i8),
        SampleFormat::I16 => input_stream!(i16),
        SampleFormat::I24 => input_stream!(cpal::I24),
        SampleFormat::I32 => input_stream!(i32),
        SampleFormat::I64 => input_stream!(i64),
        SampleFormat::U8 => input_stream!(u8),
        SampleFormat::U16 => input_stream!(u16),
        SampleFormat::U24 => input_stream!(cpal::U24),
        SampleFormat::U32 => input_stream!(u32),
        SampleFormat::U64 => input_stream!(u64),
        SampleFormat::F32 => input_stream!(f32),
        SampleFormat::F64 => input_stream!(f64),
        _ => return Err(mic_error("unsupported sample format")),
    }
    .map_err(mic_error)?;
    stream.play().map_err(mic_error)?;
    Ok((stream, audio))
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    audio: Arc<Mutex<CapturedAudio>>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let limit = config.sample_rate as usize * RECORDING_LIMIT.as_secs() as usize;
    let errors = Arc::clone(&audio);
    device.build_input_stream(
        *config,
        move |data: &[T], _| {
            if let Ok(mut captured) = audio.lock() {
                let remaining = limit.saturating_sub(captured.samples.len());
                captured
                    .samples
                    .extend(data.chunks_exact(channels).take(remaining).map(|frame| {
                        let mono = frame.iter().copied().map(f32::from_sample_).sum::<f32>()
                            / channels as f32;
                        (mono.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
                    }));
            }
        },
        move |error| {
            if let Ok(mut captured) = errors.lock() {
                captured.stream_error = Some(error.to_string());
            }
        },
        None,
    )
}

fn wav(audio: CapturedAudio) -> AppResult<Vec<u8>> {
    if let Some(error) = audio.stream_error {
        return Err(mic_error(error));
    }
    if audio.samples.len() < audio.sample_rate as usize / 4 || audio.samples.is_empty() {
        return Err(AppError::InvalidInput(
            "No usable microphone audio was recorded.".into(),
        ));
    }
    let mut buffer = Cursor::new(Vec::with_capacity(44 + audio.samples.len() * 2));
    let encode = || -> hound::Result<()> {
        let mut writer = hound::WavWriter::new(
            &mut buffer,
            hound::WavSpec {
                channels: 1,
                sample_rate: audio.sample_rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for sample in audio.samples {
            writer.write_sample(sample)?;
        }
        writer.finalize()
    };
    encode()
        .map_err(|err| AppError::External(format!("Could not encode microphone audio: {err}")))?;
    Ok(buffer.into_inner())
}

async fn transcribe(
    recorder: &Recorder,
    settings: DictationSettings,
    audio: Vec<u8>,
) -> AppResult<String> {
    let mut command = Command::new(&settings.binary_path);
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command.arg("--model").arg(settings.model_path).args([
        "--language",
        &settings.language,
        "--no-prints",
        "--output-txt",
        "--output-file",
        "-",
        "--file",
        "-",
    ]);
    let (child, mut stdin, mut stdout) = recorder.spawn_inference(command)?;
    let mut transcript = Vec::new();
    let status = tokio::time::timeout(TRANSCRIPTION_LIMIT, async {
        let (_, read, status) = tokio::join!(
            async move { stdin.write_all(&audio).await },
            stdout.read_to_end(&mut transcript),
            child.wait(),
        );
        read?;
        status
    })
    .await
    .map_err(|_| AppError::External("Local transcription timed out.".into()))??;
    if !status.success() {
        return Err(AppError::External(
            "whisper-cli could not transcribe. Check the executable version, model file, and language code in Settings → Dictation.".into(),
        ));
    }
    let transcript = String::from_utf8(transcript)
        .map_err(|_| AppError::External("whisper-cli returned invalid transcript text.".into()))?;
    Ok(transcript.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[tauri::command]
pub async fn start_dictation(app: AppHandle, settings: DictationSettings) -> AppResult<()> {
    tokio::task::spawn_blocking(move || app.state::<Recorder>().start(settings))
        .await
        .map_err(worker_error)?
}

#[tauri::command]
pub async fn stop_dictation(recorder: State<'_, Recorder>) -> AppResult<String> {
    let recording = recorder
        .take()
        .ok_or_else(|| AppError::InvalidInput("Dictation is not recording.".into()))?;
    let (settings, audio) = tokio::task::spawn_blocking(move || {
        let (settings, audio) = recording.finish()?;
        Ok::<_, AppError>((settings, wav(audio)?))
    })
    .await
    .map_err(worker_error)??;
    transcribe(&recorder, settings, audio).await
}

#[tauri::command]
pub async fn cancel_dictation(recorder: State<'_, Recorder>) -> AppResult<()> {
    if let Some(recording) = recorder.take() {
        tokio::task::spawn_blocking(move || recording.finish().map(|_| ()))
            .await
            .map_err(worker_error)??;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_an_ascii_model_path_for_non_utf8_windows_code_pages() {
        assert!(cli_model_path_supported(
            Path::new("C:/Models/base.bin"),
            false
        ));
        assert!(!cli_model_path_supported(
            Path::new("C:/Models/音声.bin"),
            false
        ));
        assert!(cli_model_path_supported(
            Path::new("C:/Models/音声.bin"),
            true
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_kills_the_registered_child_and_blocks_new_inference() {
        let recorder = Recorder::default();
        let mut command = Command::new("sleep");
        command.arg("60");
        let (child, _stdin, _stdout) = recorder.spawn_inference(command).unwrap();
        recorder.shutdown();
        let status = tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .expect("child survived shutdown")
            .unwrap();
        assert!(!status.success());
        drop(child);
        assert!(recorder.spawn_inference(Command::new("sleep")).is_err());
    }

    #[test]
    fn validates_local_binary_model_and_language_before_recording() {
        let mut settings = DictationSettings {
            binary_path: "whisper-cli".into(),
            model_path: PathBuf::new(),
            language: "auto".into(),
        };
        assert!(settings
            .validate()
            .unwrap_err()
            .to_string()
            .contains("executable"));

        settings.binary_path = std::env::current_exe().unwrap();
        assert!(settings
            .validate()
            .unwrap_err()
            .to_string()
            .contains("model file"));

        let model = tempfile::NamedTempFile::new().unwrap();
        settings.model_path = model.path().into();
        for code in ["--translate", "eng"] {
            settings.language = code.into();
            assert!(settings
                .validate()
                .unwrap_err()
                .to_string()
                .contains("language code"));
        }
        for code in ["auto", "vi", "yue"] {
            settings.language = code.into();
            assert!(settings.validate().is_ok());
        }
    }

    #[test]
    fn encodes_mono_pcm_at_the_device_sample_rate() {
        let input = CapturedAudio {
            sample_rate: 48_000,
            samples: vec![-13; 12_000],
            stream_error: None,
        };
        let data = wav(input).unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(data)).unwrap();
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().sample_rate, 48_000);
        assert_eq!(reader.len(), 12_000);
        assert_eq!(reader.samples::<i16>().next().unwrap().unwrap(), -13);
    }
}

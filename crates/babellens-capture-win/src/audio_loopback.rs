use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use babellens_core::audio::{TARGET_SAMPLE_RATE, downmix_to_mono, resample_linear};
use babellens_core::{AudioSourceTarget, BabelError, Result};
use tokio::sync::mpsc;
use tracing::{info, warn};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, WAVE_FORMAT_PCM, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0};
use windows::Win32::System::Com::{
    BLOB, CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{Interface, implement};

const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Handle to a running Windows WASAPI audio capture thread.
pub struct AudioCaptureHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AudioCaptureHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for AudioCaptureHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    tx: std_mpsc::SyncSender<windows::core::Result<IAudioClient>>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        op: windows::core::Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let res = (|| -> windows::core::Result<IAudioClient> {
            let op = op.ok()?;
            let mut hr = windows::core::HRESULT(0);
            let mut unk = None;
            unsafe { op.GetActivateResult(&mut hr, &mut unk)? };
            hr.ok()?;
            let unk = unk.ok_or_else(|| windows::core::Error::from_hresult(hr))?;
            unk.cast::<IAudioClient>()
        })();
        let _ = self.tx.send(res);
        Ok(())
    }
}

/// Start capturing mono 16 kHz PCM f32 audio chunks from the requested Windows target:
/// - `AudioSourceTarget::ProcessLoopback { pid, .. }` isolates strictly to that app's PID tree.
/// - `AudioSourceTarget::SystemLoopback` captures default render output.
/// - `AudioSourceTarget::Microphone` captures default capture input.
pub fn start_audio_capture(
    target: AudioSourceTarget,
    tx: mpsc::Sender<Vec<f32>>,
) -> Result<AudioCaptureHandle> {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();

    let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<()>>(1);

    let join = std::thread::Builder::new()
        .name("babellens-wasapi".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let init_res = run_capture_loop(target, tx, stop_clone, ready_tx);
            if let Err(e) = init_res {
                warn!("WASAPI capture loop exited with error: {e}");
            }
            CoUninitialize();
        })
        .map_err(|e| BabelError::Capture(format!("failed to spawn WASAPI thread: {e}")))?;

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(AudioCaptureHandle {
            stop,
            join: Some(join),
        }),
        Ok(Err(e)) => {
            stop.store(true, Ordering::SeqCst);
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            let _ = join.join();
            Err(BabelError::Capture(
                "timed out initializing WASAPI audio capture".into(),
            ))
        }
    }
}

unsafe fn activate_process_loopback(pid: u32) -> Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };

    let mut prop = PROPVARIANT::default();
    let inner = PROPVARIANT_0 {
        Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
            vt: VT_BLOB,
            wReserved1: 0,
            wReserved2: 0,
            wReserved3: 0,
            Anonymous: windows::Win32::System::Com::StructuredStorage::PROPVARIANT_0_0_0 {
                blob: BLOB {
                    cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                    pBlobData: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS) as *mut u8,
                },
            },
        }),
    };
    prop.Anonymous = inner;

    let (tx, rx) = std_mpsc::sync_channel(1);
    let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler { tx }.into();

    let _op = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&prop as *const PROPVARIANT),
            &handler,
        )
    }
    .map_err(|e| {
        BabelError::Capture(format!(
            "WASAPI Process Loopback activation failed (requires Windows 10 2004+ / Windows 11): {e}"
        ))
    })?;

    // Prevent PROPVARIANT Drop from freeing stack memory (`params`)
    std::mem::forget(prop);

    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(client)) => Ok(client),
        Ok(Err(e)) => Err(BabelError::Capture(format!(
            "WASAPI Process Loopback failed for PID {pid}: {e}"
        ))),
        Err(_) => Err(BabelError::Capture(format!(
            "timed out waiting for WASAPI Process Loopback for PID {pid}"
        ))),
    }
}

unsafe fn activate_default_endpoint(loopback: bool) -> Result<IAudioClient> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| BabelError::Capture(format!("MMDeviceEnumerator failed: {e}")))?;
    let flow = if loopback { eRender } else { eCapture };
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(flow, eConsole) }
        .map_err(|e| BabelError::Capture(format!("GetDefaultAudioEndpoint failed: {e}")))?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| BabelError::Capture(format!("IMMDevice::Activate failed: {e}")))?;
    Ok(client)
}

unsafe fn run_capture_loop(
    target: AudioSourceTarget,
    tx: mpsc::Sender<Vec<f32>>,
    stop: Arc<AtomicBool>,
    ready_tx: std_mpsc::SyncSender<Result<()>>,
) -> Result<()> {
    let (audio_client, wave_fmt, is_float, channels, sample_rate) = match &target {
        AudioSourceTarget::ProcessLoopback { pid, process_name } => {
            info!("Starting WASAPI Process Loopback for {process_name} (PID {pid})");
            let client = match unsafe { activate_process_loopback(*pid) } {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return Ok(());
                }
            };
            // Process loopback does not support GetMixFormat; specify 48 kHz stereo float32.
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
                nChannels: 2,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 48_000 * 2 * 4,
                nBlockAlign: 8,
                wBitsPerSample: 32,
                cbSize: 0,
            };
            if let Err(e) = unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    1_000_000, // 100 ms buffer
                    0,
                    &fmt,
                    None,
                )
            } {
                let _ = ready_tx.send(Err(BabelError::Capture(format!(
                    "IAudioClient::Initialize (process loopback) failed: {e}"
                ))));
                return Ok(());
            }
            (client, fmt, true, 2u16, 48_000u32)
        }
        AudioSourceTarget::SystemLoopback | AudioSourceTarget::Microphone { .. } => {
            let is_loopback = matches!(target, AudioSourceTarget::SystemLoopback);
            let client = match unsafe { activate_default_endpoint(is_loopback) } {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return Ok(());
                }
            };
            let mix_ptr = match unsafe { client.GetMixFormat() } {
                Ok(p) => p,
                Err(e) => {
                    let _ = ready_tx.send(Err(BabelError::Capture(format!(
                        "GetMixFormat failed: {e}"
                    ))));
                    return Ok(());
                }
            };
            let fmt = unsafe { *mix_ptr };
            let flags = if is_loopback {
                AUDCLNT_STREAMFLAGS_LOOPBACK
            } else {
                0
            };
            let init_res = unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    1_000_000,
                    0,
                    mix_ptr,
                    None,
                )
            };
            unsafe { CoTaskMemFree(Some(mix_ptr as *const _)) };
            if let Err(e) = init_res {
                let _ = ready_tx.send(Err(BabelError::Capture(format!(
                    "IAudioClient::Initialize failed: {e}"
                ))));
                return Ok(());
            }
            let is_float = fmt.wFormatTag == WAVE_FORMAT_IEEE_FLOAT as u16
                || (fmt.wFormatTag == WAVE_FORMAT_EXTENSIBLE && fmt.wBitsPerSample == 32);
            (
                client,
                fmt,
                is_float,
                fmt.nChannels,
                fmt.nSamplesPerSec,
            )
        }
    };

    let capture_client: IAudioCaptureClient = match unsafe { audio_client.GetService() } {
        Ok(c) => c,
        Err(e) => {
            let _ = ready_tx.send(Err(BabelError::Capture(format!(
                "GetService(IAudioCaptureClient) failed: {e}"
            ))));
            return Ok(());
        }
    };

    if let Err(e) = unsafe { audio_client.Start() } {
        let _ = ready_tx.send(Err(BabelError::Capture(format!(
            "IAudioClient::Start failed: {e}"
        ))));
        return Ok(());
    }

    let _ = ready_tx.send(Ok(()));

    let bytes_per_sample = (wave_fmt.wBitsPerSample / 8).max(1) as usize;

    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(15));
        while !stop.load(Ordering::Relaxed) {
            let packet_frames = match unsafe { capture_client.GetNextPacketSize() } {
                Ok(n) => n,
                Err(e) => {
                    let _ = unsafe { audio_client.Stop() };
                    return Err(BabelError::Capture(format!(
                        "WASAPI audio stream interrupted: {e}"
                    )));
                }
            };
            if packet_frames == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            if let Err(e) = unsafe {
                capture_client.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
            } {
                let _ = unsafe { audio_client.Stop() };
                return Err(BabelError::Capture(format!(
                    "WASAPI GetBuffer failed: {e}"
                )));
            }

            let total_samples = (num_frames as usize) * (channels as usize);
            let mut interleaved = Vec::with_capacity(total_samples);

            // AUDCLNT_BUFFERFLAGS_SILENT = 0x2
            if (flags & 0x2) != 0 || data_ptr.is_null() {
                interleaved.resize(total_samples, 0.0f32);
            } else if is_float && bytes_per_sample == 4 {
                let slice = unsafe {
                    std::slice::from_raw_parts(data_ptr as *const f32, total_samples)
                };
                interleaved.extend_from_slice(slice);
            } else if wave_fmt.wFormatTag == WAVE_FORMAT_PCM as u16 && bytes_per_sample == 2 {
                let slice = unsafe {
                    std::slice::from_raw_parts(data_ptr as *const i16, total_samples)
                };
                for &s in slice {
                    interleaved.push(s as f32 / i16::MAX as f32);
                }
            } else {
                interleaved.resize(total_samples, 0.0f32);
            }

            let _ = unsafe { capture_client.ReleaseBuffer(num_frames) };

            if !interleaved.is_empty() {
                let mono = downmix_to_mono(&interleaved, channels);
                let pcm_16k = resample_linear(&mono, sample_rate, TARGET_SAMPLE_RATE);
                match tx.try_send(pcm_16k) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        // Never block the WASAPI drain loop; drop oldest packet if downstream lags.
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        stop.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        }
    }

    let _ = unsafe { audio_client.Stop() };
    Ok(())
}

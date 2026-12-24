//! Native audio playback for declarative media widgets.
//!
//! On Windows the worker resolves a track through the extension's stream
//! action (or a direct/local URL), decodes it to a temporary PCM WAV with
//! ffmpeg (so mp3 / m4a / webm / opus / remote URLs all work), and plays
//! it through rodio/cpal. The UI only reads a small shared state snapshot
//! and sends commands (play queue, pause, next/prev, seek, volume).

use serde_json::Value;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct AudioState {
    pub status: String,   // stopped | loading | playing | paused | error
    pub title: String,
    pub artist: String,
    pub position: f32,
    pub duration: f32,
    pub volume: f32,
    pub muted: bool,
    pub error: String,
}

#[derive(Clone, Debug)]
pub enum AudioCmd {
    PlayQueue { ext: String, action: String, tracks: Vec<Value>, start: usize },
    TogglePause,
    Next,
    Prev,
    Seek(f32),
    SetVolume(f32),
    ToggleMute,
    Stop,
}

#[derive(Clone)]
pub struct AudioHandle {
    state: Arc<Mutex<AudioState>>,
    tx: Sender<AudioCmd>,
    pub available: bool,
}

impl AudioHandle {
    pub fn state(&self) -> AudioState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub fn play_queue(&self, ext: &str, action: &str, tracks: Vec<Value>,
                      start: usize) {
        let _ = self.tx.send(AudioCmd::PlayQueue {
            ext: ext.to_string(), action: action.to_string(), tracks, start,
        });
    }
    pub fn toggle_pause(&self) { let _ = self.tx.send(AudioCmd::TogglePause); }
    pub fn next(&self) { let _ = self.tx.send(AudioCmd::Next); }
    pub fn prev(&self) { let _ = self.tx.send(AudioCmd::Prev); }
    pub fn seek(&self, secs: f32) { let _ = self.tx.send(AudioCmd::Seek(secs)); }
    pub fn set_volume(&self, v: f32) { let _ = self.tx.send(AudioCmd::SetVolume(v)); }
    pub fn toggle_mute(&self) { let _ = self.tx.send(AudioCmd::ToggleMute); }
    pub fn stop(&self) { let _ = self.tx.send(AudioCmd::Stop); }
}

#[cfg(not(target_os = "windows"))]
pub fn spawn(_host: String, _port: u16) -> AudioHandle {
    let (tx, rx) = std::sync::mpsc::channel::<AudioCmd>();
    let state = Arc::new(Mutex::new(AudioState {
        status: "stopped".into(), volume: 1.0, ..Default::default()
    }));
    std::thread::spawn(move || { while rx.recv().is_ok() {} });
    AudioHandle { state, tx, available: false }
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use crate::host::HostClient;
    use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};
    use std::fs::{self, File};
    use std::io::{BufReader, Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::Duration;

    fn ffmpeg_exe() -> String {
        if let Ok(p) = std::env::var("CF_FFMPEG") {
            if Path::new(&p).exists() { return p; }
        }
        for p in [
            r"C:\Core\Programs\Dependences\ffmpeg\bin\ffmpeg.exe",
            r"C:\Program Files\ffmpeg\bin\ffmpeg.exe",
        ] {
            if Path::new(p).exists() { return p.to_string(); }
        }
        "ffmpeg".to_string()
    }

    fn wav_duration(path: &Path) -> f32 {
        let Ok(mut f) = File::open(path) else { return 0.0 };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return 0.0 };
        let mut hdr = [0u8; 12];
        if f.read_exact(&mut hdr).is_err() || &hdr[0..4] != b"RIFF" {
            return 0.0;
        }
        let mut byte_rate = 0u32;
        let mut data_size = 0u32;
        let mut pos = 12u64;
        while pos + 8 <= len {
            if f.seek(SeekFrom::Start(pos)).is_err() { break; }
            let mut ch = [0u8; 8];
            if f.read_exact(&mut ch).is_err() { break; }
            let id = &ch[0..4];
            let size = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
            if id == b"fmt " {
                let mut fmt = vec![0u8; size.min(64) as usize];
                if f.read_exact(&mut fmt).is_ok() && fmt.len() >= 12 {
                    byte_rate = u32::from_le_bytes(
                        [fmt[8], fmt[9], fmt[10], fmt[11]]);
                }
            } else if id == b"data" {
                data_size = size as u32;
                break;
            }
            pos += 8 + size + (size & 1);
        }
        if byte_rate > 0 && data_size > 0 {
            data_size as f32 / byte_rate as f32
        } else if byte_rate > 0 && len > 44 {
            (len - 44) as f32 / byte_rate as f32
        } else {
            0.0
        }
    }

    struct Engine {
        host: String,
        port: u16,
        client: HostClient,
        state: Arc<Mutex<AudioState>>,
        stream: Option<OutputStream>,
        handle: Option<OutputStreamHandle>,
        sink: Option<Sink>,
        queue: Vec<Value>,
        qpos: usize,
        ext: String,
        action: String,
        volume: f32,
        muted: bool,
        current_wav: Option<PathBuf>,
        last_input: Option<PathBuf>,
        counter: u64,
    }

    impl Engine {
        fn new(host: String, port: u16, state: Arc<Mutex<AudioState>>) -> Self {
            let mut client = HostClient::new(host.clone(), port);
            client.set_timeout(45);
            Engine {
                host, port, client, state, stream: None, handle: None,
                sink: None, queue: Vec::new(), qpos: 0, ext: String::new(),
                action: String::new(), volume: 1.0, muted: false,
                current_wav: None, last_input: None, counter: 0,
            }
        }

        fn set_state<F: FnOnce(&mut AudioState)>(&self, f: F) {
            if let Ok(mut st) = self.state.lock() { f(&mut st); }
        }

        fn ensure_output(&mut self) -> Result<(), String> {
            if self.stream.is_some() && self.handle.is_some() { return Ok(()); }
            let (stream, handle) = OutputStream::try_default()
                .map_err(|e| format!("audio output: {e}"))?;
            self.stream = Some(stream);
            self.handle = Some(handle);
            Ok(())
        }

        fn cleanup_paths(&mut self) {
            if let Some(p) = self.current_wav.take() {
                let _ = fs::remove_file(p);
            }
            if let Some(p) = self.last_input.take() {
                let _ = fs::remove_file(p);
            }
        }

        fn play_current(&mut self) {
            self.cleanup_paths();
            if let Some(s) = self.sink.take() { s.stop(); }
            if self.queue.is_empty() {
                self.set_state(|st| {
                    st.status = "stopped".into();
                    st.position = 0.0;
                });
                return;
            }
            let idx = self.qpos.min(self.queue.len() - 1);
            let track = self.queue[idx].clone();
            let title = track.get("title").and_then(|v| v.as_str())
                .or_else(|| track.get("name").and_then(|v| v.as_str()))
                .unwrap_or("Unknown title").to_string();
            let artist = track.get("artist").and_then(|v| v.as_str())
                .unwrap_or("").to_string();
            self.set_state(|st| {
                st.status = "loading".into();
                st.title = title.clone();
                st.artist = artist.clone();
                st.position = 0.0;
                st.duration = 0.0;
                st.error.clear();
            });
            // Resolve stream URL through the extension action or track field.
            let mut url = String::new();
            if !self.action.is_empty() && !self.ext.is_empty() {
                match self.client.action(&self.ext, &self.action, Some(&track)) {
                    Ok(v) => {
                        let val = v.get("value").cloned().unwrap_or(v);
                        if let Some(s) = val.as_str() {
                            url = s.to_string();
                        } else if let Some(s) = val.get("url").and_then(|x| x.as_str()) {
                            url = s.to_string();
                        } else if let Some(s) = val.get("file").and_then(|x| x.as_str()) {
                            url = s.to_string();
                        }
                        if let Some(l) = val.get("label").and_then(|x| x.as_str()) {
                            if !l.is_empty() {
                                self.set_state(|st| st.title = l.to_string());
                            }
                        }
                    }
                    Err(e) => {
                        self.set_state(|st| {
                            st.status = "error".into();
                            st.error = e;
                        });
                        return;
                    }
                }
            } else if let Some(s) = track.get("url").and_then(|v| v.as_str()) {
                url = s.to_string();
            }
            if url.is_empty() {
                self.set_state(|st| {
                    st.status = "error".into();
                    st.error = "no stream url returned".into();
                });
                return;
            }
            let tmp_dir = std::env::temp_dir().join("cf-native-audio");
            let _ = fs::create_dir_all(&tmp_dir);
            self.counter = self.counter.wrapping_add(1);
            let out_path = tmp_dir.join(format!("track_{}.wav", self.counter));
            let input_arg: String;
            if url.starts_with('/') {
                match self.client.fetch_bytes(&url) {
                    Ok(bytes) => {
                        let in_path = tmp_dir.join(format!("track_{}.input", self.counter));
                        if let Err(e) = fs::write(&in_path, &bytes) {
                            self.set_state(|st| {
                                st.status = "error".into();
                                st.error = format!("temp write: {e}");
                            });
                            return;
                        }
                        input_arg = in_path.to_string_lossy().to_string();
                        self.last_input = Some(in_path);
                    }
                    Err(e) => {
                        self.set_state(|st| {
                            st.status = "error".into();
                            st.error = e;
                        });
                        return;
                    }
                }
            } else if url.starts_with("http://") || url.starts_with("https://") {
                input_arg = url.clone();
            } else {
                let p = url.strip_prefix("file://").unwrap_or(&url);
                if Path::new(p).exists() {
                    input_arg = p.to_string();
                } else {
                    // Relative local file inside ext-data.
                    let rel = format!("/ext-data/{}", p.trim_start_matches('/'));
                    match self.client.fetch_bytes(&rel) {
                        Ok(bytes) => {
                            let in_path = tmp_dir.join(format!("track_{}.input", self.counter));
                            if fs::write(&in_path, &bytes).is_err() {
                                self.set_state(|st| {
                                    st.status = "error".into();
                                    st.error = "temp write failed".into();
                                });
                                return;
                            }
                            input_arg = in_path.to_string_lossy().to_string();
                            self.last_input = Some(in_path);
                        }
                        Err(e) => {
                            self.set_state(|st| {
                                st.status = "error".into();
                                st.error = e;
                            });
                            return;
                        }
                    }
                }
            }
            let ff = ffmpeg_exe();
            let out_str = out_path.to_string_lossy().to_string();
            let mut cmd = Command::new(&ff);
            cmd.args(["-y", "-loglevel", "error", "-i", &input_arg,
                      "-vn", "-acodec", "pcm_s16le",
                      "-ar", "44100", "-ac", "2", &out_str]);
            // Windows GUI subsystem: hide ffmpeg's console window (CREATE_NO_WINDOW).
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let out = cmd.output();
            let ok = out.as_ref().map(|o| o.status.success()).unwrap_or(false);
            if !ok {
                let err = out.as_ref().ok().map(|o| String::from_utf8_lossy(&o.stderr)
                    .lines().last().unwrap_or("").to_string())
                    .unwrap_or_else(|| "ffmpeg failed to start".into());
                self.set_state(|st| {
                    st.status = "error".into();
                    st.error = if err.is_empty() { "ffmpeg decode failed".into() } else { err };
                });
                return;
            }
            if let Err(e) = self.ensure_output() {
                self.set_state(|st| { st.status = "error".into(); st.error = e; });
                return;
            }
            let file = match File::open(&out_path) {
                Ok(f) => f,
                Err(e) => {
                    self.set_state(|st| {
                        st.status = "error".into();
                        st.error = format!("open wav: {e}");
                    });
                    return;
                }
            };
            let decoder = match Decoder::new(BufReader::new(file)) {
                Ok(d) => d,
                Err(e) => {
                    self.set_state(|st| {
                        st.status = "error".into();
                        st.error = format!("decode wav: {e}");
                    });
                    return;
                }
            };
            let sink = match Sink::try_new(self.handle.as_ref().unwrap()) {
                Ok(s) => s,
                Err(e) => {
                    self.set_state(|st| {
                        st.status = "error".into();
                        st.error = format!("audio sink: {e}");
                    });
                    return;
                }
            };
            let dur = wav_duration(&out_path);
            sink.set_volume(if self.muted { 0.0 } else { self.volume });
            sink.append(decoder);
            sink.play();
            self.current_wav = Some(out_path);
            self.sink = Some(sink);
            self.set_state(|st| {
                st.status = "playing".into();
                st.position = 0.0;
                st.duration = dur;
            });
        }

        fn tick(&mut self) {
            let mut finished = false;
            if let Some(sink) = &self.sink {
                let pos = sink.get_pos().as_secs_f32();
                let dur = self.state.lock().map(|s| s.duration).unwrap_or(0.0);
                let playing = self.state.lock()
                    .map(|s| s.status == "playing").unwrap_or(false);
                if playing {
                    self.set_state(|st| st.position = pos.min(st.duration.max(dur)));
                }
                if sink.empty() { finished = true; }
            }
            if finished {
                if let Some(s) = self.sink.take() { s.stop(); }
                if self.queue.len() > 1 {
                    self.qpos = (self.qpos + 1) % self.queue.len();
                    self.play_current();
                } else {
                    self.set_state(|st| {
                        st.status = "stopped".into();
                        st.position = 0.0;
                    });
                }
            }
        }

        fn toggle(&mut self) {
            let status = self.state.lock().map(|s| s.status.clone()).unwrap_or_default();
            match status.as_str() {
                "playing" => {
                    if let Some(s) = &self.sink {
                        s.pause();
                        self.set_state(|st| {
                            if let Some(s) = &self.sink { st.position = s.get_pos().as_secs_f32(); }
                            st.status = "paused".into();
                        });
                    }
                }
                "paused" => {
                    if let Some(s) = &self.sink {
                        s.play();
                        self.set_state(|st| st.status = "playing".into());
                    }
                }
                "loading" => {}
                _ => {
                    if !self.queue.is_empty() { self.play_current(); }
                }
            }
        }

        fn next(&mut self, dir: i32) {
            if self.queue.is_empty() { return; }
            if self.queue.len() == 1 {
                self.qpos = 0;
            } else if dir > 0 {
                self.qpos = (self.qpos + 1) % self.queue.len();
            } else {
                self.qpos = (self.qpos + self.queue.len() - 1) % self.queue.len();
            }
            self.play_current();
        }

        fn handle(&mut self, cmd: AudioCmd) {
            match cmd {
                AudioCmd::PlayQueue { ext, action, tracks, start } => {
                    self.ext = ext;
                    self.action = action;
                    self.queue = tracks;
                    self.qpos = if self.queue.is_empty() { 0 }
                               else { start.min(self.queue.len() - 1) };
                    self.play_current();
                }
                AudioCmd::TogglePause => self.toggle(),
                AudioCmd::Next => self.next(1),
                AudioCmd::Prev => self.next(-1),
                AudioCmd::Seek(secs) => {
                    let dur = self.state.lock().map(|s| s.duration).unwrap_or(0.0);
                    let target = secs.clamp(0.0, if dur > 0.0 { dur } else { secs.max(0.0) });
                    if let Some(s) = &self.sink {
                        if s.try_seek(Duration::from_secs_f32(target)).is_ok() {
                            self.set_state(|st| st.position = target);
                        }
                    }
                }
                AudioCmd::SetVolume(v) => {
                    self.volume = v.clamp(0.0, 1.0);
                    if let Some(s) = &self.sink {
                        s.set_volume(if self.muted { 0.0 } else { self.volume });
                    }
                    self.set_state(|st| st.volume = self.volume);
                }
                AudioCmd::ToggleMute => {
                    self.muted = !self.muted;
                    if let Some(s) = &self.sink {
                        s.set_volume(if self.muted { 0.0 } else { self.volume });
                    }
                    let m = self.muted;
                    self.set_state(|st| st.muted = m);
                }
                AudioCmd::Stop => {
                    if let Some(s) = self.sink.take() { s.stop(); }
                    self.cleanup_paths();
                    self.set_state(|st| {
                        st.status = "stopped".into();
                        st.position = 0.0;
                    });
                }
            }
        }
    }

    pub fn spawn(host: String, port: u16) -> super::AudioHandle {
        let (tx, rx) = channel::<AudioCmd>();
        let state = Arc::new(Mutex::new(AudioState {
            status: "stopped".into(), volume: 1.0, muted: false,
            ..Default::default()
        }));
        let st2 = state.clone();
        std::thread::spawn(move || {
            let mut eng = Engine::new(host, port, st2);
            loop {
                match rx.recv_timeout(Duration::from_millis(150)) {
                    Ok(cmd) => {
                        eng.handle(cmd);
                        eng.tick();
                    }
                    Err(RecvTimeoutError::Timeout) => eng.tick(),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        super::AudioHandle { state, tx, available: true }
    }
}

#[cfg(target_os = "windows")]
pub fn spawn(host: String, port: u16) -> AudioHandle {
    win::spawn(host, port)
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    #[ignore]
    fn audio_smoke_plays_local_wav() {
        // 4-second 44.1k mono 16-bit sine WAV, played through the real
        // audio worker (ffmpeg -> temp wav -> rodio/cpal).
        let dir = std::env::temp_dir().join("cf-native-audio-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("smoke.wav");
        let rate = 44100u32;
        let secs = 4u32;
        let data_len = rate * secs * 2;
        let mut buf = Vec::with_capacity(44 + data_len as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_len).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&rate.to_le_bytes());
        buf.extend_from_slice(&(rate * 2).to_le_bytes());
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..rate * secs {
            let t = i as f32 / rate as f32;
            let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 0.15 * 32767.0) as i16;
            buf.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(&path, &buf).unwrap();
        let h = spawn("127.0.0.1".into(), 8420);
        h.play_queue("", "", vec![serde_json::json!({
            "title": "smoke", "url": path.to_string_lossy() })], 0);
        std::thread::sleep(Duration::from_millis(2500));
        let st = h.state();
        eprintln!("audio smoke state: {:?}", st);
        assert!(st.status == "playing" || st.status == "paused",
                "expected playing, got {:?}", st);
        assert!(st.position > 0.2, "expected playback progress, got {:?}", st);
        h.stop();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[ignore]
    fn audio_smoke_plays_spotzero_stream() {
        let h = spawn("127.0.0.1".into(), 8420);
        h.play_queue("spotzero", "stream", vec![serde_json::json!({
            "title": "Imagine Dragons - Believer (Official Music Video)",
            "artist": "ImagineDragons", "vid": "7wtfhZwyrcc", "src": "yt"
        })], 0);
        std::thread::sleep(Duration::from_millis(6500));
        let st = h.state();
        eprintln!("spotzero audio smoke state: {:?}", st);
        assert!(st.position > 0.2, "expected Spotify stream playback, got {:?}", st);
        h.stop();
    }
}

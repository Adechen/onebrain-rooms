//! macOS built-in speech (`say`) for reading replies aloud.
//!
//! `say` renders to a WAV file that is returned to whoever asked, so the
//! audio plays on the device the user is operating (a phone on LAN access
//! included) and never on this machine's speaker. The text goes in on
//! stdin and the voice must be one `say -v ?` lists, so nothing the client
//! sends is read as a `say` option, and no shell is involved.

use std::{
    path::PathBuf,
    process::Stdio,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Path},
    http::{HeaderValue, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{io::AsyncWriteExt, process::Command};
use utils::response::ApiResponse;
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError, routes::voicebox::MAX_SPEAK_CHARS};

const SAY: &str = "/usr/bin/say";
const SAY_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_MACOS_VOICE: &str = "Meijia";
/// Use the voice chosen in System Settings > Accessibility > Spoken
/// Content. Siri voices can be chosen there but are not listed by
/// `say -v ?` and cannot be named with `-v`; `say` without `-v` uses them.
pub const SYSTEM_VOICE: &str = "system";

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route("/speech/macos/voices", get(voices))
        .route("/speech/macos", post(speak))
        .route(
            "/speech/settings/{scope}",
            get(get_settings).put(put_settings),
        )
        .route(
            "/speech/export",
            post(export)
                .layer(DefaultBodyLimit::max(MAX_EXPORT_BYTES))
                .layer(middleware::from_fn(this_mac_only)),
        )
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------
//
// A reply or script rendered as one WAV, with SRT subtitles, saved side by
// side in this Mac's Downloads folder for voice-overs. Only the desktop app
// (or a browser on this Mac) may write there; browsers on LAN access get the
// files as ordinary downloads instead and are refused here.

/// About an hour of Voicebox audio (24 kHz, 32-bit float).
const MAX_EXPORT_BYTES: usize = 512 * 1024 * 1024;
const MAX_SRT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STEM_CHARS: usize = 80;
const DEFAULT_STEM: &str = "OneBrain speech";

async fn this_mac_only(request: axum::extract::Request, next: middleware::Next) -> Response {
    if !crate::lan::is_local_request(&request) {
        return ApiError::Forbidden("Saving to Downloads works only on this Mac.".to_string())
            .into_response();
    }
    next.run(request).await
}

/// A file name stem safe on macOS: no path separators, colons, control
/// characters or leading dots, at most `MAX_STEM_CHARS` characters.
fn safe_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let stem: String = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_start_matches(['.', ' '])
        .chars()
        .take(MAX_STEM_CHARS)
        .collect();
    let stem = stem.trim().to_string();
    if stem.is_empty() {
        DEFAULT_STEM.to_string()
    } else {
        stem
    }
}

#[derive(Debug, Serialize)]
pub struct SavedExport {
    pub wav: String,
    pub srt: String,
}

fn is_wav(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

/// Writes `stem.wav` and `stem.srt` into `dir`, never replacing a file: the
/// first free `stem`, `stem (2)`, ... is used for both.
async fn save_export(
    dir: &std::path::Path,
    stem: &str,
    wav: &[u8],
    srt: &str,
) -> Result<SavedExport, ApiError> {
    use tokio::fs::OpenOptions;
    tokio::fs::create_dir_all(dir).await?;
    for n in 1..=999 {
        let name = if n == 1 {
            stem.to_string()
        } else {
            format!("{stem} ({n})")
        };
        let wav_path = dir.join(format!("{name}.wav"));
        let srt_path = dir.join(format!("{name}.srt"));
        if tokio::fs::try_exists(&srt_path).await? {
            continue;
        }
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&wav_path)
            .await
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        };
        file.write_all(wav).await?;
        file.flush().await?;
        let written = async {
            let mut subtitles = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&srt_path)
                .await?;
            subtitles.write_all(srt.as_bytes()).await?;
            subtitles.flush().await
        }
        .await;
        if let Err(err) = written {
            let _ = tokio::fs::remove_file(&wav_path).await;
            return Err(err.into());
        }
        return Ok(SavedExport {
            wav: wav_path.to_string_lossy().into_owned(),
            srt: srt_path.to_string_lossy().into_owned(),
        });
    }
    Err(ApiError::Conflict(
        "Too many files with this name in Downloads.".to_string(),
    ))
}

fn downloads_dir() -> Option<PathBuf> {
    dirs::download_dir().or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
}

async fn export(multipart: Multipart) -> Result<Json<ApiResponse<SavedExport>>, ApiError> {
    let dir = downloads_dir()
        .ok_or_else(|| ApiError::BadRequest("No Downloads folder on this Mac.".to_string()))?;
    Ok(Json(ApiResponse::success(
        export_into(&dir, multipart).await?,
    )))
}

/// The upload's `name`, `wav` and `srt` fields, checked and saved in `dir`.
async fn export_into(
    dir: &std::path::Path,
    mut multipart: Multipart,
) -> Result<SavedExport, ApiError> {
    let bad = |msg: &str| ApiError::BadRequest(msg.to_string());
    let mut name = String::new();
    let mut wav: Option<Vec<u8>> = None;
    let mut srt: Option<String> = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| ApiError::BadRequest(format!("Invalid upload: {err}")))?
    {
        let read_err = |err: axum::extract::multipart::MultipartError| {
            ApiError::BadRequest(format!("Invalid upload: {err}"))
        };
        match field.name() {
            Some("name") => name = field.text().await.map_err(read_err)?,
            Some("wav") => wav = Some(field.bytes().await.map_err(read_err)?.to_vec()),
            Some("srt") => srt = Some(field.text().await.map_err(read_err)?),
            _ => {}
        }
    }
    let wav = wav.ok_or_else(|| bad("The audio is missing."))?;
    let srt = srt.ok_or_else(|| bad("The subtitles are missing."))?;
    if !is_wav(&wav) {
        return Err(bad("The audio is not a WAV file."));
    }
    if srt.len() > MAX_SRT_BYTES {
        return Err(bad("The subtitles are too long."));
    }
    save_export(dir, &safe_stem(&name), &wav, &srt).await
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------
//
// The read-aloud settings live here rather than only in the page's
// localStorage: the desktop app's backend takes a new port on every launch,
// so the web view sees a new origin with empty storage and the settings
// (voice, speed, auto-read) were lost on each restart. The server keeps the
// object as the page sent it; the page checks every field when it reads it.
// Most settings are shared; mute belongs to the device (`desktop` for the
// app, `lan` for browsers on LAN access), each in its own file.

const SETTINGS_SCOPES: [&str; 3] = ["shared", "desktop", "lan"];
/// Room for a full pronunciation dictionary in `shared`: 200 entries of 40 +
/// 80 characters, up to 3 bytes each in UTF-8, is about 76 KB.
const MAX_SETTINGS_BYTES: usize = 256 * 1024;

fn settings_file(scope: &str) -> Result<String, ApiError> {
    if SETTINGS_SCOPES.contains(&scope) {
        Ok(format!("speech-settings-{scope}.json"))
    } else {
        Err(ApiError::BadRequest(format!(
            "Unknown settings scope: {scope}"
        )))
    }
}

fn settings_path(scope: &str) -> Result<PathBuf, ApiError> {
    Ok(utils::assets::asset_dir().join(settings_file(scope)?))
}

/// The saved settings object, or None when nothing (valid) was saved yet.
async fn read_settings(path: &std::path::Path) -> Option<Value> {
    let bytes = tokio::fs::read(path).await.ok()?;
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
}

/// A settings object as it is stored: a JSON object of bounded size.
fn checked_settings(value: &Value) -> Result<Vec<u8>, ApiError> {
    if !value.is_object() {
        return Err(ApiError::BadRequest(
            "Speech settings must be an object".into(),
        ));
    }
    let bytes = serde_json::to_vec(value)
        .map_err(|err| ApiError::BadRequest(format!("Invalid speech settings: {err}")))?;
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err(ApiError::BadRequest("Speech settings are too large".into()));
    }
    Ok(bytes)
}

/// Replace the file in one step, so a reader never sees half of it.
async fn write_settings(path: &std::path::Path, bytes: &[u8]) -> Result<(), ApiError> {
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    if let Err(err) = tokio::fs::write(&tmp, bytes).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(err.into());
    }
    if let Err(err) = tokio::fs::rename(&tmp, path).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(err.into());
    }
    Ok(())
}

async fn get_settings(
    Path(scope): Path<String>,
) -> Result<Json<ApiResponse<Option<Value>>>, ApiError> {
    Ok(Json(ApiResponse::success(
        read_settings(&settings_path(&scope)?).await,
    )))
}

async fn put_settings(
    Path(scope): Path<String>,
    Json(value): Json<Value>,
) -> Result<Json<ApiResponse<()>>, ApiError> {
    let path = settings_path(&scope)?;
    let bytes = checked_settings(&value)?;
    write_settings(&path, &bytes).await?;
    Ok(Json(ApiResponse::success(())))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MacVoice {
    pub name: String,
    pub locale: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MacVoices {
    pub available: bool,
    pub default_voice: String,
    pub voices: Vec<MacVoice>,
}

/// Lines look like `Meijia              zh_TW    # 你好，我叫美佳。`; a name may
/// hold spaces and brackets (`Eddy (中文（台灣）)`).
pub fn parse_voices(output: &str) -> Vec<MacVoice> {
    output
        .lines()
        .filter_map(|line| {
            let (head, _) = line.split_once('#')?;
            let head = head.trim_end();
            let (name, locale) = head.rsplit_once(char::is_whitespace)?;
            let name = name.trim();
            let looks_like_locale = locale.contains('_')
                && locale
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_');
            (!name.is_empty() && looks_like_locale).then(|| MacVoice {
                name: name.to_string(),
                locale: locale.to_string(),
            })
        })
        .collect()
}

async fn installed_voices() -> Option<Vec<MacVoice>> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(SAY).args(["-v", "?"]).output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| parse_voices(&String::from_utf8_lossy(&output.stdout)))
}

/// How long the installed-voice list is trusted. Listing takes ~0.35 s,
/// which used to be paid before every sentence.
const VOICE_CACHE_TTL: Duration = Duration::from_secs(300);

/// The installed voices as last listed.
#[derive(Default)]
pub struct VoiceCache {
    listed: Option<(Instant, Vec<MacVoice>)>,
}

impl VoiceCache {
    /// The cached list, if it is fresh and has `voice`. A voice missing from
    /// the list may have just been downloaded, so that asks for a new list.
    pub fn lookup(&self, voice: &str, now: Instant) -> Option<Vec<MacVoice>> {
        let (at, voices) = self.listed.as_ref()?;
        (now.duration_since(*at) < VOICE_CACHE_TTL && voices.iter().any(|v| v.name == voice))
            .then(|| voices.clone())
    }

    pub fn store(&mut self, voices: Vec<MacVoice>, now: Instant) {
        self.listed = Some((now, voices));
    }
}

static VOICE_CACHE: Mutex<VoiceCache> = Mutex::new(VoiceCache { listed: None });

/// List the voices now and remember the list.
async fn refresh_voices() -> Option<Vec<MacVoice>> {
    let voices = installed_voices().await?;
    if let Ok(mut cache) = VOICE_CACHE.lock() {
        cache.store(voices.clone(), Instant::now());
    }
    Some(voices)
}

/// The installed voices for checking `voice`, from the cache when it can.
async fn voices_for(voice: &str) -> Option<Vec<MacVoice>> {
    let cached = VOICE_CACHE
        .lock()
        .ok()
        .and_then(|cache| cache.lookup(voice, Instant::now()));
    match cached {
        Some(voices) => Some(voices),
        None => refresh_voices().await,
    }
}

async fn voices() -> Json<ApiResponse<MacVoices>> {
    // The settings page asks for this: always a fresh list.
    let voices = refresh_voices().await;
    Json(ApiResponse::success(MacVoices {
        available: voices.is_some(),
        default_voice: DEFAULT_MACOS_VOICE.to_string(),
        voices: voices.unwrap_or_default(),
    }))
}

#[derive(Debug, Deserialize)]
pub struct SpeakRequest {
    pub text: String,
    #[serde(default)]
    pub voice: Option<String>,
}

/// The arguments for one rendering. The text is not among them: it goes in
/// on stdin, so a reply starting with `-` is still just text.
pub fn say_args(voice: &str, out: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    if voice != SYSTEM_VOICE {
        args.push("-v".into());
        args.push(voice.into());
    }
    args.extend([
        "-o".into(),
        out.as_os_str().to_owned(),
        "--file-format=WAVE".into(),
        "--data-format=LEI16@22050".into(),
    ]);
    args
}

/// The voice asked for, or the default.
pub fn requested_voice(request: &SpeakRequest) -> &str {
    request
        .voice
        .as_deref()
        .map(str::trim)
        .filter(|voice| !voice.is_empty())
        .unwrap_or(DEFAULT_MACOS_VOICE)
}

/// Checks the text and picks the voice: the requested one if installed.
pub fn checked_request(
    request: &SpeakRequest,
    installed: &[MacVoice],
) -> Result<(String, String), ApiError> {
    let text = request.text.trim();
    if text.is_empty() {
        return Err(ApiError::BadRequest("Nothing to read aloud.".to_string()));
    }
    if text.chars().count() > MAX_SPEAK_CHARS {
        return Err(ApiError::BadRequest(format!(
            "Text is longer than {MAX_SPEAK_CHARS} characters."
        )));
    }
    let voice = requested_voice(request);
    if voice != SYSTEM_VOICE && !installed.iter().any(|installed| installed.name == voice) {
        return Err(ApiError::BadRequest(format!(
            "The macOS voice \"{voice}\" is not installed."
        )));
    }
    Ok((text.to_string(), voice.to_string()))
}

/// Removes the rendered file however the request ends.
struct TempWav(PathBuf);

impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub async fn render(text: &str, voice: &str) -> Result<Vec<u8>, ApiError> {
    let out = TempWav(std::env::temp_dir().join(format!("onebrain-say-{}.wav", Uuid::new_v4())));
    let mut child = Command::new(SAY)
        .args(say_args(voice, &out.0))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| ApiError::Conflict(format!("Could not start macOS speech: {err}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await?;
        // Dropping stdin closes it, which tells `say` the text is complete.
    }
    let output = tokio::time::timeout(SAY_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| ApiError::Conflict("macOS speech took too long.".to_string()))??;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(ApiError::Conflict(format!(
            "macOS speech failed: {}",
            detail.trim()
        )));
    }
    Ok(tokio::fs::read(&out.0).await?)
}

async fn speak(Json(request): Json<SpeakRequest>) -> Result<Response, ApiError> {
    let unavailable = || ApiError::Conflict("macOS speech is not available here.".to_string());
    if !cfg!(target_os = "macos") {
        return Err(unavailable());
    }
    let requested = requested_voice(&request);
    // The system voice needs no list: it is never passed to `say`.
    let installed = if requested == SYSTEM_VOICE {
        Vec::new()
    } else {
        voices_for(requested).await.ok_or_else(unavailable)?
    };
    let (text, voice) = checked_request(&request, &installed)?;
    let audio = render(&text, &voice).await?;
    let mut response = (StatusCode::OK, Body::from(audio)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_names_are_safe() {
        assert_eq!(
            safe_stem("OneBrain codex 2026-12-27 1850"),
            "OneBrain codex 2026-12-27 1850"
        );
        assert_eq!(safe_stem("../../etc/passwd"), "etc passwd");
        assert_eq!(safe_stem("a\\b:c\nd\u{0}e"), "a b c d e");
        assert_eq!(safe_stem(" .hidden "), "hidden");
        assert_eq!(safe_stem("  /// "), DEFAULT_STEM);
        assert_eq!(safe_stem(&"講".repeat(200)).chars().count(), MAX_STEM_CHARS);
        assert!(is_wav(b"RIFF\0\0\0\0WAVEfmt "));
        assert!(!is_wav(b"RIFF\0\0\0\0AVI "));
        assert!(!is_wav(b"RIFF"));
    }

    #[tokio::test]
    async fn only_this_mac_saves_to_downloads() {
        use axum::{extract::ConnectInfo, http::Request};
        use tower::ServiceExt;
        let app = Router::new()
            .route("/x", post(|| async { "saved" }))
            .layer(middleware::from_fn(this_mac_only));
        let call = |peer: &str, host: &str, origin: Option<&str>| {
            let mut builder = Request::post("/x").header(header::HOST, host);
            if let Some(origin) = origin {
                builder = builder.header(header::ORIGIN, origin);
            }
            let mut request = builder.body(Body::empty()).unwrap();
            request
                .extensions_mut()
                .insert(ConnectInfo(peer.parse::<std::net::SocketAddr>().unwrap()));
            let app = app.clone();
            async move { app.oneshot(request).await.unwrap().status() }
        };
        let app_origin = Some("http://127.0.0.1:23751");
        assert_eq!(
            call("127.0.0.1:5000", "127.0.0.1:23751", app_origin).await,
            StatusCode::OK
        );
        // A phone on LAN access, `tailscale serve` (loopback peer, outside
        // host) and another site in a local browser are all refused.
        assert_eq!(
            call(
                "192.168.1.9:5000",
                "192.168.1.2:4433",
                Some("https://192.168.1.2:4433")
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(
                "127.0.0.1:5000",
                "mac.tail1234.ts.net",
                Some("https://mac.tail1234.ts.net")
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(
                "127.0.0.1:5000",
                "127.0.0.1:23751",
                Some("https://evil.example")
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn export_upload_is_checked_and_saved() {
        use axum::{extract::State, http::Request};
        use tower::ServiceExt;
        let dir = tempfile::tempdir().unwrap();
        let app = Router::new()
            .route(
                "/x",
                post(
                    |State(dir): State<PathBuf>, multipart: Multipart| async move {
                        export_into(&dir, multipart)
                            .await
                            .map(|saved| Json(ApiResponse::<SavedExport>::success(saved)))
                    },
                ),
            )
            .with_state(dir.path().to_path_buf());
        let upload = |fields: &[(&str, &[u8])]| {
            let mut body = Vec::new();
            for (name, value) in fields {
                body.extend_from_slice(
                    format!(
                        "--B\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"f\"\r\n\r\n"
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(value);
                body.extend_from_slice(b"\r\n");
            }
            body.extend_from_slice(b"--B--\r\n");
            let request = Request::post("/x")
                .header(header::CONTENT_TYPE, "multipart/form-data; boundary=B")
                .body(Body::from(body))
                .unwrap();
            let app = app.clone();
            async move { app.oneshot(request).await.unwrap().status() }
        };
        let wav: &[u8] = b"RIFF\0\0\0\0WAVEdata";
        assert_eq!(
            upload(&[
                ("name", "../講稿".as_bytes()),
                ("wav", wav),
                ("srt", "1\n".as_bytes())
            ])
            .await,
            StatusCode::OK
        );
        assert_eq!(std::fs::read(dir.path().join("講稿.wav")).unwrap(), wav);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("講稿.srt")).unwrap(),
            "1\n"
        );
        // Missing or wrong parts are refused and nothing more is written.
        assert_eq!(upload(&[("wav", wav)]).await, StatusCode::BAD_REQUEST);
        assert_eq!(upload(&[("srt", b"1")]).await, StatusCode::BAD_REQUEST);
        assert_eq!(
            upload(&[("wav", b"ID3 not a wav"), ("srt", b"1")]).await,
            StatusCode::BAD_REQUEST
        );
        let long = vec![b'a'; MAX_SRT_BYTES + 1];
        assert_eq!(
            upload(&[("wav", wav), ("srt", &long)]).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[tokio::test]
    async fn exports_never_replace_files() {
        let dir = tempfile::tempdir().unwrap();
        let wav = b"RIFF\0\0\0\0WAVE".to_vec();
        let first = save_export(dir.path(), "talk", &wav, "1\n").await.unwrap();
        assert!(first.wav.ends_with("/talk.wav") && first.srt.ends_with("/talk.srt"));
        // Either file of a pair taken: the next free name is used for both.
        std::fs::write(dir.path().join("talk (2).srt"), "theirs").unwrap();
        std::fs::write(dir.path().join("talk (3).wav"), "theirs").unwrap();
        let next = save_export(dir.path(), "talk", &wav, "2\n").await.unwrap();
        assert!(next.wav.ends_with("/talk (4).wav") && next.srt.ends_with("/talk (4).srt"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("talk (2).srt")).unwrap(),
            "theirs"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("talk (3).wav")).unwrap(),
            "theirs"
        );
        assert_eq!(std::fs::read(&next.wav).unwrap(), wav);
        assert_eq!(std::fs::read_to_string(&next.srt).unwrap(), "2\n");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 6);
    }

    #[tokio::test]
    async fn settings_round_trip_and_bad_input() {
        let dir = std::env::temp_dir().join(format!("onebrain-speech-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(settings_file("shared").unwrap());

        assert_eq!(read_settings(&path).await, None, "nothing saved yet");
        let value = serde_json::json!({"muted": false, "auto": true, "rate": 1.2});
        write_settings(&path, &checked_settings(&value).unwrap())
            .await
            .unwrap();
        assert_eq!(read_settings(&path).await, Some(value));
        // Only the file itself is left behind.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

        assert!(checked_settings(&serde_json::json!([1])).is_err());
        assert!(checked_settings(&serde_json::json!("x")).is_err());
        let big = serde_json::json!({ "x": "a".repeat(MAX_SETTINGS_BYTES) });
        assert!(checked_settings(&big).is_err());
        // The largest dictionary the page allows still fits.
        let entry = serde_json::json!({ "term": "術".repeat(40), "say": "語".repeat(80) });
        let full = serde_json::json!({ "lexicon": vec![entry; 200], "rate": 1.0 });
        assert!(checked_settings(&full).is_ok());

        // A damaged or non-object file reads as nothing saved.
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(read_settings(&path).await, None);
        std::fs::write(&path, b"[1,2]").unwrap();
        assert_eq!(read_settings(&path).await, None);
        std::fs::remove_dir_all(&dir).unwrap();

        // Only the known scopes map to a file; nothing else reaches the disk.
        assert_eq!(
            settings_file("desktop").unwrap(),
            "speech-settings-desktop.json"
        );
        for scope in ["../x", "other", "", "shared/../lan"] {
            assert!(settings_file(scope).is_err(), "{scope}");
        }
    }

    const SAMPLE: &str = "Albert              en_US    # Hello! My name is Albert.\n\
Bad News            en_US    # Hello! My name is Bad News.\n\
Eddy (中文（台灣）)       zh_TW    # 你好，我叫Eddy。\n\
Meijia              zh_TW    # 你好，我叫美佳。\n\
garbage line without a hash\n";

    fn voices() -> Vec<MacVoice> {
        parse_voices(SAMPLE)
    }

    fn request(text: &str, voice: Option<&str>) -> SpeakRequest {
        SpeakRequest {
            text: text.to_string(),
            voice: voice.map(str::to_string),
        }
    }

    #[test]
    fn parses_names_with_spaces_and_brackets() {
        let names: Vec<_> = voices().into_iter().map(|v| (v.name, v.locale)).collect();
        assert_eq!(
            names,
            vec![
                ("Albert".to_string(), "en_US".to_string()),
                ("Bad News".to_string(), "en_US".to_string()),
                ("Eddy (中文（台灣）)".to_string(), "zh_TW".to_string()),
                ("Meijia".to_string(), "zh_TW".to_string()),
            ]
        );
    }

    #[test]
    fn only_installed_voices_and_sane_text_pass() {
        let installed = voices();
        assert_eq!(
            checked_request(&request(" 你好 ", None), &installed).unwrap(),
            ("你好".to_string(), "Meijia".to_string())
        );
        assert_eq!(
            checked_request(&request("hi", Some("Bad News")), &installed)
                .unwrap()
                .1,
            "Bad News"
        );
        // An option-looking voice is just an unknown voice.
        assert!(checked_request(&request("hi", Some("-o")), &installed).is_err());
        assert!(checked_request(&request("hi", Some("Nobody")), &installed).is_err());
        assert!(checked_request(&request("  ", None), &installed).is_err());
        let long = "字".repeat(MAX_SPEAK_CHARS + 1);
        assert!(checked_request(&request(&long, None), &installed).is_err());
    }

    #[test]
    fn the_system_voice_is_allowed_and_passes_no_voice_argument() {
        let installed = voices();
        assert_eq!(
            checked_request(&request("hi", Some(SYSTEM_VOICE)), &installed)
                .unwrap()
                .1,
            SYSTEM_VOICE
        );
        let args = say_args(SYSTEM_VOICE, std::path::Path::new("/tmp/x.wav"));
        assert!(!args.iter().any(|arg| arg == "-v"));
        assert_eq!(args[0], "-o");
    }

    #[test]
    fn the_voice_cache_is_used_while_fresh_and_refreshed_for_new_voices() {
        let start = Instant::now();
        let mut cache = VoiceCache::default();
        assert!(cache.lookup("Meijia", start).is_none(), "empty at first");
        cache.store(voices(), start);
        assert!(
            cache
                .lookup("Meijia", start + Duration::from_secs(10))
                .is_some()
        );
        // Just downloaded, not in the list yet: ask again.
        assert!(cache.lookup("Siri Voice 3", start).is_none());
        // Too old: ask again.
        assert!(cache.lookup("Meijia", start + VOICE_CACHE_TTL).is_none());
    }

    #[test]
    fn text_never_goes_in_the_arguments() {
        let args = say_args("Meijia", std::path::Path::new("/tmp/x.wav"));
        assert_eq!(
            args,
            vec![
                "-v",
                "Meijia",
                "-o",
                "/tmp/x.wav",
                "--file-format=WAVE",
                "--data-format=LEI16@22050"
            ]
            .into_iter()
            .map(std::ffi::OsString::from)
            .collect::<Vec<_>>()
        );
    }

    /// Renders to a file (`-o`), so nothing plays on the speaker.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn renders_a_wav_with_an_installed_voice() {
        let installed = installed_voices().await.expect("say is available");
        let voice = installed
            .iter()
            .find(|v| v.name == DEFAULT_MACOS_VOICE)
            .or_else(|| installed.first())
            .expect("a voice is installed")
            .name
            .clone();
        // Starts with a dash: must still be read as text, not an option.
        let audio = render("-o 測試。", &voice).await.unwrap();
        assert_eq!(&audio[..4], b"RIFF");
        assert_eq!(&audio[8..12], b"WAVE");
        assert!(audio.len() > 1000);
    }
}

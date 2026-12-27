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
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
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

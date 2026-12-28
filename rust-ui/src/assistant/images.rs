//! Image attachments for assistant chats: off-thread decoding, downscaling, metadata-stripping
//! re-encoding, base64 encoding, and lazy thumbnail / full-resolution texture loading.
use crate::{Result, project::store::Book};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, RgbaImage,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    imageops::FilterType,
    metadata::Orientation,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    io::{Cursor, Read},
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

/// Maximum images attached to one user prompt.
pub const MAX_PER_PROMPT: usize = 8;
/// Maximum images sent across one conversation request (current prompt + earlier turns).
pub const MAX_TOTAL_IMAGES: usize = 20;
/// Maximum combined normalized image bytes sent in one request.
pub const MAX_TOTAL_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum normalized bytes for a single stored image.
pub const MAX_ENCODED_BYTES: usize = 4 * 1024 * 1024;
/// Maximum raw input bytes read from a dropped/picked file.
const MAX_INPUT_BYTES: u64 = 20 * 1024 * 1024;
/// Maximum input image dimension before decoding (prevents decompression bombs).
const MAX_INPUT_DIM: u32 = 16_384;
/// Maximum input memory allocation during decode.
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;
/// Maximum long edge of normalized images sent to vision models.
const MAX_LONG_EDGE: u32 = 1568;
/// Re-encode large PNGs above this threshold as JPEG (quality 85%) if smaller.
const PNG_TO_JPEG_THRESHOLD: usize = 500 * 1024;
/// Long edge of compact thumbnails displayed in composer and chat history.
const THUMB_LONG_EDGE: u32 = 128;
/// Maximum cached thumbnail textures in memory.
const MAX_THUMB_CACHE: usize = 128;

/// Lightweight image metadata persisted per message in chat history JSONL.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// 64 lowercase hex characters: SHA-256 of the normalized image bytes.
    pub hash: String,
    /// `"image/png"` or `"image/jpeg"`.
    pub mime: String,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Attachment {
    pub fn valid_hash(hash: &str) -> bool {
        hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    pub fn ext(&self) -> Option<&'static str> {
        match self.mime.as_str() {
            "image/png" => Some("png"),
            "image/jpeg" => Some("jpg"),
            _ => None,
        }
    }

    /// Safe sidecar filename `<sha256>.<ext>`, or `None` if metadata is invalid.
    pub fn file_name(&self) -> Option<String> {
        let ext = self.ext()?;
        Self::valid_hash(&self.hash).then(|| format!("{}.{ext}", self.hash))
    }

    pub fn display_name(&self) -> &str {
        self.name.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("Image")
    }
}

/// Normalized image ready to be staged in the composer and saved to sidecar storage.
#[derive(Clone)]
pub struct PreparedImage {
    pub meta: Attachment,
    pub bytes: Vec<u8>,
    pub thumb: ColorImage,
}

/// Decoded image payload passed to multimodal HTTP backends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagePart {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Standard RFC 4648 base64 encoder without extra dependencies.
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

fn sanitize_name(name: Option<String>) -> Option<String> {
    let raw = name?;
    let trimmed = raw.trim();
    let clean: String = trimmed.chars().filter(|c| !c.is_control()).take(80).collect();
    (!clean.is_empty()).then_some(clean)
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_INPUT_DIM);
    limits.max_image_height = Some(MAX_INPUT_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits
}

/// Decodes raw file bytes (PNG, JPEG, or BMP), downscales to `MAX_LONG_EDGE`, strips metadata by
/// re-encoding, and prefers PNG unless large photos exceed ~500 KB (re-encoded as JPEG 85%).
pub fn normalize_bytes(raw: &[u8], name: Option<String>) -> Result<PreparedImage> {
    if raw.is_empty() {
        return Err("Image file is empty.".into());
    }
    if raw.len() as u64 > MAX_INPUT_BYTES {
        return Err("Image exceeds the 20 MB size limit.".into());
    }
    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|_| "Could not recognize image format. Use PNG, JPEG, or BMP.")?;
    match reader.format() {
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Bmp) => {}
        _ => return Err("Unsupported image format. Use PNG, JPEG, or BMP.".into()),
    }
    reader.limits(decode_limits());
    let mut decoder = reader.into_decoder().map_err(|e| format!("Could not decode image: {e}"))?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| format!("Could not decode image: {e}"))?;
    img.apply_orientation(orientation);
    normalize_dynamic(img, name)
}

/// Normalizes raw RGBA8 pixels (e.g. from clipboard) into a metadata-free PNG/JPEG attachment.
pub fn normalize_rgba(rgba: Vec<u8>, width: u32, height: u32, name: Option<String>) -> Result<PreparedImage> {
    let pixel_bytes = u64::from(width).saturating_mul(u64::from(height)).saturating_mul(4);
    if width == 0
        || height == 0
        || width > MAX_INPUT_DIM
        || height > MAX_INPUT_DIM
        || pixel_bytes > MAX_DECODE_ALLOC
    {
        return Err("Clipboard image has unsupported dimensions.".into());
    }
    let img = RgbaImage::from_raw(width, height, rgba).ok_or("Clipboard image data is incomplete.")?;
    normalize_dynamic(DynamicImage::ImageRgba8(img), name)
}

fn normalize_dynamic(img: DynamicImage, name: Option<String>) -> Result<PreparedImage> {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("Image has zero size.".into());
    }
    let scaled = if w.max(h) > MAX_LONG_EDGE {
        img.resize(MAX_LONG_EDGE, MAX_LONG_EDGE, FilterType::Lanczos3)
    } else {
        img
    };
    let (width, height) = (scaled.width(), scaled.height());
    let rgba = scaled.to_rgba8();

    // Build compact thumbnail before encoding.
    let thumb_img = if width.max(height) > THUMB_LONG_EDGE {
        scaled.resize(THUMB_LONG_EDGE, THUMB_LONG_EDGE, FilterType::Triangle).to_rgba8()
    } else {
        rgba.clone()
    };
    let thumb = ColorImage::from_rgba_unmultiplied(
        [thumb_img.width() as usize, thumb_img.height() as usize],
        thumb_img.as_raw(),
    );

    // Encode PNG first (crisp for pinouts/screenshots and preserves alpha cleanly).
    let mut png_bytes = Vec::new();
    PngEncoder::new(&mut png_bytes)
        .write_image(rgba.as_raw(), width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("Could not encode PNG: {e}"))?;

    // For large photos above 500 KB, try JPEG quality 85% (composited on white) and pick smaller.
    let (bytes, mime) = if png_bytes.len() > PNG_TO_JPEG_THRESHOLD {
        let rgb = flatten_on_white(&rgba);
        let mut jpg_bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg_bytes, 85)
            .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
            .map_err(|e| format!("Could not encode JPEG: {e}"))?;
        if jpg_bytes.len() < png_bytes.len() {
            (jpg_bytes, "image/jpeg".to_owned())
        } else {
            (png_bytes, "image/png".to_owned())
        }
    } else {
        (png_bytes, "image/png".to_owned())
    };

    if bytes.len() > MAX_ENCODED_BYTES {
        return Err("Normalized image still exceeds the 4 MB limit. Try a smaller image.".into());
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
    let hash: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let meta = Attachment { hash, mime, width, height, name: sanitize_name(name) };
    Ok(PreparedImage { meta, bytes, thumb })
}

fn flatten_on_white(rgba: &RgbaImage) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((rgba.width() as usize) * (rgba.height() as usize) * 3);
    for px in rgba.pixels() {
        let a = u16::from(px[3]);
        let inv = 255 - a;
        rgb.push(((u16::from(px[0]) * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((u16::from(px[1]) * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((u16::from(px[2]) * a + 255 * inv + 127) / 255) as u8);
    }
    rgb
}

/// Decodes stored normalized bytes into an `egui::ColorImage`, optionally downscaled for thumbnails.
pub fn decode_color_image(bytes: &[u8], max_long_edge: Option<u32>) -> Result<ColorImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "Stored image format is invalid.")?;
    reader.limits(decode_limits());
    let img = reader.decode().map_err(|e| format!("Could not decode stored image: {e}"))?;
    let img = match max_long_edge {
        Some(limit) if img.width().max(img.height()) > limit => img.resize(limit, limit, FilterType::Triangle),
        _ => img,
    };
    let rgba = img.to_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// Reads and normalizes one image file from disk (bounded to `MAX_INPUT_BYTES`).
pub fn load_and_normalize_file(path: &std::path::Path) -> Result<PreparedImage> {
    let name = path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
    let file = File::open(path).map_err(|e| format!("Could not read image: {e}"))?;
    if !file.metadata().map_err(|e| format!("Could not inspect image: {e}"))?.is_file() {
        return Err("Selected path is not a regular file.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("Could not read image: {e}"))?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err("Image exceeds the 20 MB size limit.".into());
    }
    normalize_bytes(&bytes, name)
}

pub enum ImageInput {
    Path(PathBuf),
    Bytes { bytes: Vec<u8>, name: Option<String> },
    Clipboard,
}

enum WorkResult {
    Attached(u64, std::result::Result<PreparedImage, String>),
    Thumb(String, std::result::Result<ColorImage, String>),
    Preview(String, std::result::Result<ColorImage, String>),
}

/// Active full-resolution image preview overlay.
pub struct Preview {
    pub attachment: Attachment,
    pub texture: Option<TextureHandle>,
    pub error: Option<String>,
}

/// Manages off-thread image normalization, clipboard paste, and lazy texture loading for chat UI.
pub struct ImageStore {
    /// Completed normalized images waiting in the composer before sending.
    pub pending: Vec<PreparedImage>,
    /// Number of background attach/paste jobs currently decoding.
    pub loading: usize,
    /// Generation counter incremented on `reset()` so stale decode jobs are discarded.
    generation: u64,
    /// In-memory bytes for images created in the current chat session (even when chat saving is off).
    pub memory: BTreeMap<String, Vec<u8>>,
    /// Cached thumbnail textures keyed by SHA-256 hash.
    thumbs: BTreeMap<String, TextureHandle>,
    /// Access order for LRU thumbnail eviction.
    thumb_order: VecDeque<String>,
    /// Thumbnail hashes currently being decoded off-thread.
    thumb_pending: BTreeSet<String>,
    /// Thumbnail hashes that failed to load (avoids retrying every frame).
    thumb_failed: BTreeSet<String>,
    /// Timestamp of the last non-empty `Event::Paste` so `Ctrl+V` key-up doesn't double-paste.
    last_text_paste: Option<Instant>,
    /// Whether `Ctrl+V` key-down already triggered a clipboard check on this press.
    pasted_on_down: bool,
    /// Open full-resolution preview overlay, if any.
    pub preview: Option<Preview>,
    /// Active multi-file chooser dialog, if any.
    pub chooser: Option<crate::project::folder::MultiRequest>,
    tx: Sender<WorkResult>,
    rx: Receiver<WorkResult>,
}

impl Default for ImageStore {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pending: Vec::new(),
            loading: 0,
            generation: 0,
            memory: BTreeMap::new(),
            thumbs: BTreeMap::new(),
            thumb_order: VecDeque::new(),
            thumb_pending: BTreeSet::new(),
            thumb_failed: BTreeSet::new(),
            last_text_paste: None,
            pasted_on_down: false,
            preview: None,
            chooser: None,
            tx,
            rx,
        }
    }
}

impl ImageStore {
    /// Decides whether `Ctrl+V` / `Cmd+V` events should check the clipboard for an image.
    pub fn should_paste_image(&mut self, key_down: bool, key_up: bool, text_paste: bool) -> bool {
        if text_paste {
            self.last_text_paste = Some(Instant::now());
            self.pasted_on_down = false;
            return false;
        }
        if key_down {
            self.pasted_on_down = true;
            return true;
        }
        if key_up {
            if std::mem::take(&mut self.pasted_on_down) {
                return false;
            }
            if self.last_text_paste.take().is_some_and(|at| at.elapsed() < Duration::from_millis(500)) {
                return false;
            }
            return true;
        }
        false
    }

    /// Queues one or more image inputs for off-thread decoding/normalization.
    pub fn attach(&mut self, inputs: Vec<ImageInput>, ctx: &Context) -> Option<String> {
        let room = MAX_PER_PROMPT.saturating_sub(self.pending.len() + self.loading);
        if room == 0 {
            return Some(format!("You can attach up to {MAX_PER_PROMPT} images per message."));
        }
        let overflow = inputs.len() > room;
        let epoch = self.generation;
        for input in inputs.into_iter().take(room) {
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            if thread::Builder::new()
                .name("siflux-image".into())
                .spawn(move || {
                    let res = match input {
                        ImageInput::Path(path) => load_and_normalize_file(&path).map_err(|e| e.to_string()),
                        ImageInput::Bytes { bytes, name } => {
                            normalize_bytes(&bytes, name).map_err(|e| e.to_string())
                        }
                        ImageInput::Clipboard => read_clipboard_image().map_err(|e| e.to_string()),
                    };
                    let _ = tx.send(WorkResult::Attached(epoch, res));
                    ctx.request_repaint();
                })
                .is_ok()
            {
                self.loading += 1;
            }
        }
        overflow.then(|| format!("Attached up to {MAX_PER_PROMPT} images per message; extra images were skipped."))
    }

    /// Directly stages an already-prepared image (used in tests and synchronous helpers).
    #[cfg(test)]
    pub fn stage_prepared(&mut self, prepared: PreparedImage, ctx: &Context) {
        if self.pending.len() < MAX_PER_PROMPT {
            let hash = prepared.meta.hash.clone();
            let tex =
                ctx.load_texture(format!("chat-thumb-{hash}"), prepared.thumb.clone(), TextureOptions::LINEAR);
            self.insert_thumb(hash.clone(), tex);
            self.memory.insert(hash, prepared.bytes.clone());
            self.pending.push(prepared);
        }
    }

    /// Polls background decode/load results and returns any user-facing error message.
    /// Does zero disk I/O so the UI thread never blocks; sidecars are persisted in `write_chat`.
    pub fn poll(&mut self, ctx: &Context) -> Option<String> {
        let mut error = None;
        if let Some(chooser) = &self.chooser
            && let Ok(selection) = chooser.result.try_recv()
        {
            self.chooser = None;
            match selection {
                Ok(paths) if !paths.is_empty() => {
                    let inputs = paths.into_iter().map(ImageInput::Path).collect();
                    error = self.attach(inputs, ctx);
                }
                Ok(_) => {}
                Err(msg) => error = Some(msg.to_owned()),
            }
        }
        while let Ok(item) = self.rx.try_recv() {
            match item {
                WorkResult::Attached(epoch, Ok(prepared)) => {
                    if epoch != self.generation {
                        continue;
                    }
                    self.loading = self.loading.saturating_sub(1);
                    if self.pending.len() >= MAX_PER_PROMPT {
                        error = Some(format!("You can attach up to {MAX_PER_PROMPT} images per message."));
                        continue;
                    }
                    let hash = prepared.meta.hash.clone();
                    let tex = ctx.load_texture(
                        format!("chat-thumb-{hash}"),
                        prepared.thumb.clone(),
                        TextureOptions::LINEAR,
                    );
                    self.insert_thumb(hash.clone(), tex);
                    self.memory.insert(hash, prepared.bytes.clone());
                    self.pending.push(prepared);
                }
                WorkResult::Attached(epoch, Err(msg)) => {
                    if epoch != self.generation {
                        continue;
                    }
                    self.loading = self.loading.saturating_sub(1);
                    // Empty clipboard paste is silent; real decode errors are shown.
                    if !msg.is_empty() {
                        error = Some(msg);
                    }
                }
                WorkResult::Thumb(hash, Ok(image)) => {
                    self.thumb_pending.remove(&hash);
                    let tex = ctx.load_texture(format!("chat-thumb-{hash}"), image, TextureOptions::LINEAR);
                    self.insert_thumb(hash, tex);
                }
                WorkResult::Thumb(hash, Err(_)) => {
                    self.thumb_pending.remove(&hash);
                    self.thumb_failed.insert(hash);
                }
                WorkResult::Preview(hash, Ok(image)) => {
                    if let Some(preview) = &mut self.preview
                        && preview.attachment.hash == hash
                    {
                        preview.texture =
                            Some(ctx.load_texture(format!("chat-preview-{hash}"), image, TextureOptions::LINEAR));
                        preview.error = None;
                    }
                }
                WorkResult::Preview(hash, Err(msg)) => {
                    if let Some(preview) = &mut self.preview
                        && preview.attachment.hash == hash
                    {
                        preview.error = Some(msg);
                    }
                }
            }
        }
        error
    }

    fn touch_thumb(&mut self, hash: &str) {
        if self.thumb_order.back().is_some_and(|h| h == hash) {
            return;
        }
        if let Some(pos) = self.thumb_order.iter().position(|h| h == hash) {
            self.thumb_order.remove(pos);
        }
        self.thumb_order.push_back(hash.to_owned());
    }

    fn insert_thumb(&mut self, hash: String, tex: TextureHandle) {
        while self.thumbs.len() >= MAX_THUMB_CACHE {
            if let Some(oldest) = self.thumb_order.pop_front() {
                self.thumbs.remove(&oldest);
            } else {
                break;
            }
        }
        self.touch_thumb(&hash);
        self.thumbs.insert(hash, tex);
    }

    /// Returns a cached thumbnail texture, or kicks off lazy off-thread loading if not yet loaded.
    pub fn thumbnail(
        &mut self,
        attachment: &Attachment,
        book: &Book,
        folder: &str,
        ctx: &Context,
    ) -> Option<&TextureHandle> {
        if self.thumbs.contains_key(&attachment.hash) {
            self.touch_thumb(&attachment.hash);
            return self.thumbs.get(&attachment.hash);
        }
        if !self.thumb_pending.contains(&attachment.hash) && !self.thumb_failed.contains(&attachment.hash) {
            let hash = attachment.hash.clone();
            let attachment = attachment.clone();
            let mem = self.memory.get(&hash).cloned();
            let root = if mem.is_none() {
                match book.chat_image_root() {
                    Ok(dir) => Some(dir),
                    Err(_) => {
                        self.thumb_failed.insert(hash);
                        return None;
                    }
                }
            } else {
                None
            };
            let folder = folder.to_owned();
            let tx = self.tx.clone();
            let ctx = ctx.clone();
            let hash_bg = hash.clone();
            if thread::Builder::new()
                .name("siflux-thumb".into())
                .spawn(move || {
                    let bytes = match mem {
                        Some(b) => Ok(b),
                        None => crate::project::store::chats::load_chat_image_from(
                            root.as_ref().expect("root cloned when mem is None"),
                            &folder,
                            &attachment,
                        )
                        .map_err(|e| e.to_string()),
                    };
                    let res = bytes
                        .and_then(|b| decode_color_image(&b, Some(THUMB_LONG_EDGE)).map_err(|e| e.to_string()));
                    let _ = tx.send(WorkResult::Thumb(hash_bg, res));
                    ctx.request_repaint();
                })
                .is_ok()
            {
                self.thumb_pending.insert(hash);
            }
        }
        None
    }

    /// Opens the full-resolution preview overlay and loads the image off-thread.
    pub fn open_preview(&mut self, attachment: Attachment, book: &Book, folder: &str, ctx: &Context) {
        let hash = attachment.hash.clone();
        self.preview = Some(Preview { attachment: attachment.clone(), texture: None, error: None });
        let mem = self.memory.get(&hash).cloned();
        let root = if mem.is_none() {
            match book.chat_image_root() {
                Ok(dir) => Some(dir),
                Err(e) => {
                    if let Some(preview) = &mut self.preview {
                        preview.error = Some(e.to_string());
                    }
                    return;
                }
            }
        } else {
            None
        };
        let folder = folder.to_owned();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        if thread::Builder::new()
            .name("siflux-preview".into())
            .spawn(move || {
                let bytes = match mem {
                    Some(b) => Ok(b),
                    None => crate::project::store::chats::load_chat_image_from(
                        root.as_ref().expect("root cloned when mem is None"),
                        &folder,
                        &attachment,
                    )
                    .map_err(|e| e.to_string()),
                };
                let res = bytes.and_then(|b| decode_color_image(&b, None).map_err(|e| e.to_string()));
                let _ = tx.send(WorkResult::Preview(hash, res));
                ctx.request_repaint();
            })
            .is_err()
            && let Some(preview) = &mut self.preview
        {
            preview.error = Some("Could not start image loader.".into());
        }
    }

    pub fn close_preview(&mut self) {
        self.preview = None;
    }

    pub fn remove_pending(&mut self, index: usize) {
        if index < self.pending.len() {
            self.pending.remove(index);
        }
    }

    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    /// Resets per-chat transient state (pending attachments, in-flight jobs, chooser, memory bytes).
    pub fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = 0;
        self.pending.clear();
        self.chooser = None;
        self.preview = None;
        self.memory.clear();
        self.thumb_failed.clear();
    }

    /// Clears transient failure flags when switching chat folders.
    pub fn folder_changed(&mut self) {
        self.thumb_failed.clear();
    }

    /// Loads raw normalized bytes for an attachment (from in-memory cache or sidecar file).
    pub fn load_bytes(&self, attachment: &Attachment, book: Option<&Book>, folder: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.memory.get(&attachment.hash) {
            return Some(bytes.clone());
        }
        book?.load_chat_image(folder, attachment).ok()
    }
}

/// Reads an image from the system clipboard on a worker thread. Returns empty error string when the
/// clipboard does not currently hold an image so normal paste stays silent.
fn read_clipboard_image() -> Result<PreparedImage> {
    #[cfg(test)]
    {
        Err("".into())
    }
    #[cfg(not(test))]
    {
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some()
            && let Some(res) = read_wayland_clipboard_image()
        {
            return res;
        }
        let Ok(mut clipboard) = arboard::Clipboard::new() else {
            return Err("".into());
        };
        let Ok(img) = clipboard.get_image() else {
            return Err("".into());
        };
        let width = u32::try_from(img.width).map_err(|_| "Clipboard image is too large.")?;
        let height = u32::try_from(img.height).map_err(|_| "Clipboard image is too large.")?;
        normalize_rgba(img.bytes.into_owned(), width, height, Some("Pasted image".into()))
    }
}

#[cfg(all(target_os = "linux", not(test)))]
fn read_wayland_clipboard_image() -> Option<Result<PreparedImage>> {
    use std::process::{Command, Stdio};
    let types =
        Command::new("wl-paste").arg("--list-types").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    if !types.status.success() {
        return None;
    }
    let list = String::from_utf8_lossy(&types.stdout);
    let mime = ["image/png", "image/jpeg", "image/bmp"]
        .into_iter()
        .find(|wanted| list.lines().any(|line| line.trim() == *wanted))?;
    let mut child = Command::new("wl-paste")
        .args(["--no-newline", "--type", mime])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    let mut stdout = child.stdout.take()?;
    let read_res = stdout.by_ref().take(MAX_INPUT_BYTES + 1).read_to_end(&mut bytes);
    let status = child.wait().ok()?;
    if !status.success() || read_res.is_err() || bytes.is_empty() {
        return None;
    }
    Some(normalize_bytes(&bytes, Some("Pasted image".into())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(w: u32, h: u32) -> Vec<u8> {
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = (x.wrapping_mul(37) ^ y.wrapping_mul(17)) as u8;
                rgba[i + 1] = (x.wrapping_mul(13).wrapping_add(y.wrapping_mul(53))) as u8;
                rgba[i + 2] = ((x ^ y).wrapping_mul(29)) as u8;
                rgba[i + 3] = 255;
            }
        }
        let mut out = Vec::new();
        PngEncoder::new(&mut out).write_image(&rgba, w, h, image::ExtendedColorType::Rgba8).unwrap();
        out
    }

    #[test]
    fn base64_encodes_rfc4648_vectors() {
        for (raw, expected) in
            [(&b""[..], ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foobar", "Zm9vYmFy")]
        {
            assert_eq!(base64_encode(raw), expected);
        }
    }

    #[test]
    fn normalizes_png_downscales_large_images_and_strips_metadata() {
        // Small crisp PNG stays PNG and preserves dimensions.
        let small = sample_png(64, 32);
        let prepared = normalize_bytes(&small, Some("pinout.png".into())).unwrap();
        assert_eq!(prepared.meta.mime, "image/png");
        assert_eq!((prepared.meta.width, prepared.meta.height), (64, 32));
        assert_eq!(prepared.meta.name.as_deref(), Some("pinout.png"));
        assert!(Attachment::valid_hash(&prepared.meta.hash));
        assert_eq!(prepared.meta.file_name(), Some(format!("{}.png", prepared.meta.hash)));

        // Oversized image is downscaled to <= 1568px on the long edge and large noisy photo switches to JPEG.
        let huge = sample_png(2400, 1200);
        assert!(huge.len() > PNG_TO_JPEG_THRESHOLD);
        let scaled = normalize_bytes(&huge, Some("board.png".into())).unwrap();
        assert_eq!((scaled.meta.width, scaled.meta.height), (1568, 784));
        assert_eq!(scaled.meta.mime, "image/jpeg");
        assert!(scaled.bytes.len() < huge.len());
        assert!(scaled.thumb.size[0].max(scaled.thumb.size[1]) <= THUMB_LONG_EDGE as usize);

        // Corrupt or unsupported bytes are rejected cleanly.
        assert!(normalize_bytes(b"", None).is_err());
        assert!(normalize_bytes(b"not an image", None).is_err());

        // Raw RGBA normalization (clipboard path) works and rejects bad or oversized dimensions.
        let rgba = [20u8, 120, 220, 255].repeat(8 * 4);
        let pasted = normalize_rgba(rgba, 8, 4, Some("Pasted image".into())).unwrap();
        assert_eq!((pasted.meta.width, pasted.meta.height), (8, 4));
        assert_eq!(pasted.meta.mime, "image/png");
        assert!(normalize_rgba(vec![], 0, 4, None).is_err());
        assert!(normalize_rgba(vec![], 16_384, 16_384, None).is_err());

        // EXIF Orientation 6 (90° CW) is applied before stripping metadata.
        let mut jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg, 90)
            .write_image(&[100u8; 4 * 2 * 3], 4, 2, image::ExtendedColorType::Rgb8)
            .unwrap();
        let exif_app1: &[u8] = &[
            0xFF, 0xE1, 0x00, 0x22, // APP1 marker + length (34 bytes)
            b'E', b'x', b'i', b'f', 0x00, 0x00, // Exif header
            b'M', b'M', 0x00, 0x2A, 0x00, 0x00, 0x00, 0x08, // Big-endian TIFF, IFD0 at 8
            0x00, 0x01, // 1 IFD entry
            0x01, 0x12, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x06, 0x00, 0x00, // Orientation = 6
            0x00, 0x00, 0x00, 0x00, // Next IFD = 0
        ];
        let mut oriented = Vec::with_capacity(jpg.len() + exif_app1.len());
        oriented.extend_from_slice(&jpg[..2]); // SOI
        oriented.extend_from_slice(exif_app1);
        oriented.extend_from_slice(&jpg[2..]);
        let rotated = normalize_bytes(&oriented, Some("photo.jpg".into())).unwrap();
        assert_eq!((rotated.meta.width, rotated.meta.height), (2, 4));
    }

    #[test]
    fn paste_detector_handles_winit_key_up_and_suppresses_text_paste() {
        let mut store = ImageStore::default();
        // Text paste followed by key-up must not trigger an image paste.
        assert!(!store.should_paste_image(false, false, true));
        assert!(!store.should_paste_image(false, true, false));
        // Key-up without prior text paste (real egui-winit image paste) triggers once.
        assert!(store.should_paste_image(false, true, false));
        // Key-down followed by key-up triggers only once on key-down.
        assert!(store.should_paste_image(true, false, false));
        assert!(!store.should_paste_image(false, true, false));
    }
}

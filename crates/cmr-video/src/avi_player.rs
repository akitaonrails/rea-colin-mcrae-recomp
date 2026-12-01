//! Pure-Rust RIFF `.avi` (`msvc`/`CRAM` Microsoft Video 1) software backend
//! implementing [`cmr_core::video_player::VideoBackend`] (`FUN_004af8a0`,
//! `FUN_004afbd0`, `FUN_004afdd0`, `FUN_004afcc0`, `FUN_004afd20`, `FUN_004afa00`).

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use cmr_core::display::DisplayExtent;
use cmr_core::video_player::{MovieRect, VideoBackend};
use cmr_formats::avi::{AviError, AviMovie, decode_msvideo1_8bit, parse_avi};
use cmr_formats::riff_palette::PaletteEntry;

use crate::{SoftwarePresentedFrame, SoftwareRgba8Error};

/// Errors produced by [`SoftwareAviBackend`].
#[derive(Debug, Eq, PartialEq)]
pub enum SoftwareAviError {
    Io(String),
    Format(AviError),
    NotOpen,
    Present(SoftwareRgba8Error),
}

impl fmt::Display for SoftwareAviError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "AVI I/O error: {msg}"),
            Self::Format(err) => write!(f, "AVI format error: {err}"),
            Self::NotOpen => write!(f, "AVI backend is not open"),
            Self::Present(err) => write!(f, "AVI presentation error: {err}"),
        }
    }
}

impl std::error::Error for SoftwareAviError {}

struct ActiveAviStream {
    bytes: Vec<u8>,
    movie: AviMovie,
    palette: Box<[PaletteEntry; 256]>,
    picture: Vec<u8>,
    decoded_frames: usize,
}

/// Pure-Rust `VideoBackend` decoding RIFF `AVI ` (`CRAM` / `MSVC` 8-bit) streams
/// into [`SoftwarePresentedFrame`]s without WinMM `mciSendCommandA`.
#[derive(Default)]
pub struct SoftwareAviBackend {
    root: Option<PathBuf>,
    in_memory_clips: BTreeMap<String, Vec<u8>>,
    stream: Option<ActiveAviStream>,
    bounds: Option<MovieRect>,
    playing: bool,
    paused: bool,
}

impl SoftwareAviBackend {
    #[must_use]
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            in_memory_clips: BTreeMap::new(),
            stream: None,
            bounds: None,
            playing: false,
            paused: false,
        }
    }

    /// Register an in-memory `.avi` payload (for deterministic contract testing
    /// or `AssetStore`-backed loading without direct filesystem reads).
    pub fn register_clip(&mut self, key: impl Into<String>, bytes: Vec<u8>) {
        self.in_memory_clips.insert(key.into(), bytes);
    }

    #[must_use]
    pub const fn is_playing(&self) -> bool {
        self.playing && !self.paused
    }

    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    #[must_use]
    pub const fn bounds(&self) -> Option<MovieRect> {
        self.bounds
    }

    /// Whether all frames in the opened stream have been decoded.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.stream
            .as_ref()
            .is_none_or(|s| s.decoded_frames >= s.movie.frames.len())
    }

    /// Advance the active clip to `elapsed_ms` and return the current frame.
    pub fn decode_at_ms(
        &mut self,
        elapsed_ms: u32,
    ) -> Result<Option<SoftwarePresentedFrame>, SoftwareAviError> {
        let Some(stream) = self.stream.as_mut() else {
            return Err(SoftwareAviError::NotOpen);
        };
        if !self.playing {
            return Ok(None);
        }
        if !self.paused {
            let period = u64::from(stream.movie.micros_per_frame.max(1));
            let target = ((u64::from(elapsed_ms) * 1000) / period) as usize + 1;
            let limit = target.min(stream.movie.frames.len());
            let (w, h) = (stream.movie.width as usize, stream.movie.height as usize);
            while stream.decoded_frames < limit {
                let range = stream.movie.frames[stream.decoded_frames].clone();
                decode_msvideo1_8bit(&mut stream.picture, w, h, &stream.bytes[range])
                    .map_err(SoftwareAviError::Format)?;
                stream.decoded_frames += 1;
            }
        }
        let frame = SoftwarePresentedFrame::from_indexed(
            DisplayExtent {
                width: stream.movie.width as u16,
                height: stream.movie.height as u16,
            },
            stream.picture.clone().into_boxed_slice(),
            stream.palette.clone(),
        )
        .map_err(SoftwareAviError::Present)?;
        Ok(Some(frame))
    }

    fn load_bytes(&self, requested: &str) -> Result<Vec<u8>, SoftwareAviError> {
        let norm = requested.replace('\\', "/");
        if let Some(bytes) = self
            .in_memory_clips
            .get(requested)
            .or_else(|| self.in_memory_clips.get(&norm))
        {
            return Ok(bytes.clone());
        }
        let base = self
            .root
            .as_ref()
            .map_or_else(|| PathBuf::from(&norm), |r| r.join(&norm));
        std::fs::read(&base).map_err(|e| SoftwareAviError::Io(e.to_string()))
    }
}

impl VideoBackend for SoftwareAviBackend {
    type Error = SoftwareAviError;

    fn open(&mut self, path: &str) -> Result<(), Self::Error> {
        let bytes = self.load_bytes(path)?;
        let movie = parse_avi(&bytes).map_err(SoftwareAviError::Format)?;
        let mut pal = [PaletteEntry {
            red: 0,
            green: 0,
            blue: 0,
            flags: 0,
        }; 256];
        for (idx, &[r, g, b]) in movie.palette.iter().take(256).enumerate() {
            pal[idx] = PaletteEntry {
                red: r,
                green: g,
                blue: b,
                flags: 0,
            };
        }
        let picture = vec![0u8; (movie.width * movie.height) as usize];
        self.stream = Some(ActiveAviStream {
            bytes,
            movie,
            palette: Box::new(pal),
            picture,
            decoded_frames: 0,
        });
        self.playing = false;
        self.paused = false;
        Ok(())
    }

    fn set_bounds(&mut self, rect: MovieRect) -> Result<(), Self::Error> {
        if self.stream.is_none() {
            return Err(SoftwareAviError::NotOpen);
        }
        self.bounds = Some(rect);
        Ok(())
    }

    fn play(&mut self) -> Result<(), Self::Error> {
        if self.stream.is_none() {
            return Err(SoftwareAviError::NotOpen);
        }
        self.playing = true;
        self.paused = false;
        Ok(())
    }

    fn toggle_pause(&mut self) -> Result<(), Self::Error> {
        if self.stream.is_none() {
            return Err(SoftwareAviError::NotOpen);
        }
        self.paused = !self.paused;
        Ok(())
    }

    fn close(&mut self) -> Result<(), Self::Error> {
        self.stream = None;
        self.bounds = None;
        self.playing = false;
        self.paused = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cmr_core::intro_video::{PlaybackInput, PumpMode};
    use cmr_core::video_player::{MovieOutcome, run_movie};

    fn synthetic_cram_avi(solid_index: u8) -> Vec<u8> {
        // Minimal 4x4 8bpp CRAM AVI with 1 solid-color block (`[solid_index, 0x80]`) + EOF `[0, 0]`.
        let frame_payload = [solid_index, 0x80, 0x00, 0x00];
        let mut strf = Vec::new();
        strf.extend_from_slice(&40u32.to_le_bytes()); // biSize
        strf.extend_from_slice(&4i32.to_le_bytes()); // biWidth
        strf.extend_from_slice(&4i32.to_le_bytes()); // biHeight
        strf.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        strf.extend_from_slice(&8u16.to_le_bytes()); // biBitCount
        strf.extend_from_slice(b"CRAM"); // biCompression
        strf.extend_from_slice(&16u32.to_le_bytes()); // biSizeImage
        strf.extend_from_slice(&0i32.to_le_bytes());
        strf.extend_from_slice(&0i32.to_le_bytes());
        strf.extend_from_slice(&2u32.to_le_bytes()); // biClrUsed = 2
        strf.extend_from_slice(&0u32.to_le_bytes());
        // 2 BGRA RGBQUAD entries: [0,0,0,0], [30,20,210,0] (RGB = 210, 20, 30)
        strf.extend_from_slice(&[0, 0, 0, 0, 30, 20, 210, 0]);

        let chunk = |id: &[u8; 4], body: &[u8]| -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(id);
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(body);
            if body.len() % 2 == 1 {
                out.push(0);
            }
            out
        };
        let list = |kind: &[u8; 4], children: &[Vec<u8>]| -> Vec<u8> {
            let mut body = kind.to_vec();
            for c in children {
                body.extend_from_slice(c);
            }
            chunk(b"LIST", &body)
        };

        let mut avih = vec![0u8; 56];
        avih[0..4].copy_from_slice(&40_000u32.to_le_bytes()); // 25 fps
        let mut strh = vec![0u8; 56];
        strh[0..4].copy_from_slice(b"vids");
        strh[4..8].copy_from_slice(b"msvc");

        let hdrl = list(
            b"hdrl",
            &[
                chunk(b"avih", &avih),
                list(b"strl", &[chunk(b"strh", &strh), chunk(b"strf", &strf)]),
            ],
        );
        let movi = list(b"movi", &[chunk(b"00db", &frame_payload)]);
        let mut riff_body = b"AVI ".to_vec();
        riff_body.extend_from_slice(&hdrl);
        riff_body.extend_from_slice(&movi);
        chunk(b"RIFF", &riff_body)
    }

    #[test]
    fn software_avi_backend_decodes_cram_and_runs_video_player_state_machine() {
        let mut backend = SoftwareAviBackend::new(None);
        backend.register_clip("Avi/Zoom.avi", synthetic_cram_avi(1));

        backend.open("Avi/Zoom.avi").unwrap();
        backend
            .set_bounds(MovieRect {
                x: 0,
                y: 0,
                width: 640,
                height: 480,
            })
            .unwrap();
        backend.play().unwrap();
        let frame = backend.decode_at_ms(0).unwrap().unwrap();
        assert_eq!(frame.pixels(), &[1; 16]);
        assert_eq!(frame.palette()[1].red, 210);
        assert!(backend.is_finished());

        let outcome = run_movie(
            &mut backend,
            "Avi/Zoom.avi",
            MovieRect {
                x: 0,
                y: 0,
                width: 320,
                height: 240,
            },
            PumpMode::Interactive,
            [
                PlaybackInput {
                    space: true,
                    ..PlaybackInput::default()
                },
                PlaybackInput {
                    mci_notify: true,
                    ..PlaybackInput::default()
                },
            ],
        )
        .unwrap();
        assert_eq!(outcome, MovieOutcome::Completed);
    }

    #[test]
    fn software_avi_backend_rejects_malformed_data_and_unopened_calls() {
        let mut backend = SoftwareAviBackend::new(None);
        assert_eq!(backend.play(), Err(SoftwareAviError::NotOpen));
        backend.register_clip("bad.avi", b"RIFF\x04\x00\x00\x00WAVE".to_vec());
        assert_eq!(
            backend.open("bad.avi"),
            Err(SoftwareAviError::Format(AviError::NotAvi))
        );
    }
}

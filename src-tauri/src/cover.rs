use crate::media_protocol::media_url_to_path;
use crate::scan::RawTrack;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub fn detect_image_format(header: &[u8]) -> Option<&'static str> {
    if header.len() >= 3 && header[0..3] == [0xff, 0xd8, 0xff] {
        return Some("jpg");
    }
    if header.len() >= 8 && header[0..8] == [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] {
        return Some("png");
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        return Some("webp");
    }
    if header.len() >= 6 && (&header[0..6] == b"GIF87a" || &header[0..6] == b"GIF89a") {
        return Some("gif");
    }
    None
}

pub fn export_cover_with_chooser(
    track: Option<&RawTrack>,
    cover_url: &str,
    choose: impl FnOnce(&str, &str) -> Option<PathBuf>,
) -> &'static str {
    let Some(track) = track else {
        return "error";
    };
    if track.cover.as_deref() != Some(cover_url) {
        return "error";
    }
    let Some(source_path) = media_url_to_path(cover_url) else {
        return "error";
    };
    let Ok(mut f) = File::open(&source_path) else {
        return "error";
    };
    let mut header = [0u8; 12];
    let n = f.read(&mut header).unwrap_or(0);
    let Some(ext) = detect_image_format(&header[..n]) else {
        return "error";
    };

    let joined = match (&track.artist, track.title.as_str()) {
        (Some(a), t) if !a.is_empty() && !t.is_empty() => format!("{a} - {t}"),
        (Some(a), _) if !a.is_empty() => a.clone(),
        (_, t) => t.to_string(),
    };
    let sanitized: String = joined
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32
            {
                '_'
            } else {
                c
            }
        })
        .take(130)
        .collect();
    let base_title = if sanitized.trim().is_empty() {
        "osu!wave"
    } else {
        sanitized.trim()
    };
    let default_name = format!("{base_title} - cover.{ext}");

    let Some(dest) = choose(&default_name, ext) else {
        return "cancel";
    };

    let dest_ext = dest
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if dest_ext.as_deref() != Some(ext) {
        return "error";
    }

    if crate::media_protocol::normalize_path(&dest)
        != crate::media_protocol::normalize_path(&source_path)
    {
        if std::fs::copy(&source_path, &dest).is_err() {
            return "error";
        }
    }
    "saved"
}

pub fn save_original_cover(
    track: Option<&RawTrack>,
    cover_url: &str,
    dialog_title: &str,
) -> &'static str {
    export_cover_with_chooser(track, cover_url, |default_name, ext| {
        let pictures_dir = std::env::var_os("USERPROFILE")
            .map(|p| Path::new(&p).join("Pictures"))
            .filter(|p| p.exists());

        let mut dialog = rfd::FileDialog::new()
            .set_title(dialog_title)
            .set_file_name(default_name)
            .add_filter(&ext.to_ascii_uppercase(), &[ext]);
        if let Some(dir) = pictures_dir {
            dialog = dialog.set_directory(dir);
        }
        dialog.save_file()
    })
}

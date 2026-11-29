//! Release archive extraction (`.zip` on Windows/macOS, `.tar.gz` on Linux).
//!
//! The legacy prototype opened every archive as a zip, so Linux `.tar.gz` updates always
//! failed. The archive kind now comes from the asset name.

use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

use super::{ARCHIVE_BINARY_FALLBACKS, RELEASE_BINARY_NAME, executable_file_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    TarGz,
}

impl ArchiveKind {
    pub fn from_file_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".zip") {
            Some(ArchiveKind::Zip)
        } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            Some(ArchiveKind::TarGz)
        } else {
            None
        }
    }
}

pub fn extract(kind: ArchiveKind, archive: &Path, dest: &Path) -> io::Result<()> {
    match kind {
        ArchiveKind::Zip => extract_zip(archive, dest),
        ArchiveKind::TarGz => extract_tar_gz(archive, dest),
    }
}

/// Keeps only normal path parts, so entries cannot escape `dest` (`..`, absolute paths,
/// drive prefixes).
fn sanitized_relative(raw: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in raw.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn invalid(err: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err.to_string())
}

fn extract_zip(archive: &Path, dest: &Path) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(invalid)?;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(invalid)?;
        let Some(relative) = entry.enclosed_name().and_then(|p| sanitized_relative(&p)) else {
            continue;
        };
        let target = dest.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&target)?;
        io::copy(&mut entry, &mut out)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(())
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> io::Result<()> {
    let decoder = flate2::read::GzDecoder::new(File::open(archive)?);
    let mut tar = tar::Archive::new(decoder);
    tar.set_preserve_permissions(true);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        // Releases only carry files and folders; skip links and special entries.
        if !(kind.is_file() || kind.is_dir()) {
            continue;
        }
        let path = entry.path()?.into_owned();
        if sanitized_relative(&path).is_none() {
            continue;
        }
        // `unpack_in` re-checks the path against `dest`.
        entry.unpack_in(dest)?;
    }
    Ok(())
}

/// Finds the app executable at the archive root or one folder down.
///
/// Returns `(executable, payload_root)`, where `payload_root` is the folder that also holds
/// `assets/`.
pub fn find_binary(extract_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let names: Vec<String> = std::iter::once(RELEASE_BINARY_NAME)
        .chain(ARCHIVE_BINARY_FALLBACKS.iter().copied())
        .map(executable_file_name)
        .collect();
    let find_in = |dir: &Path| {
        names
            .iter()
            .map(|name| dir.join(name))
            .find(|candidate| candidate.is_file())
    };
    if let Some(bin) = find_in(extract_dir) {
        return Some((bin, extract_dir.to_path_buf()));
    }
    let mut subdirs: Vec<PathBuf> = fs::read_dir(extract_dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_dir()))
        .map(|entry| entry.path())
        .collect();
    subdirs.sort();
    subdirs
        .into_iter()
        .find_map(|dir| find_in(&dir).map(|bin| (bin, dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn bin_name() -> String {
        executable_file_name(RELEASE_BINARY_NAME)
    }

    #[test]
    fn kind_from_name() {
        assert_eq!(
            ArchiveKind::from_file_name("duckx-canvas-windows-x64.zip"),
            Some(ArchiveKind::Zip)
        );
        assert_eq!(
            ArchiveKind::from_file_name("duckx-canvas-linux-x64.tar.gz"),
            Some(ArchiveKind::TarGz)
        );
        assert_eq!(
            ArchiveKind::from_file_name("x.TGZ"),
            Some(ArchiveKind::TarGz)
        );
        assert_eq!(ArchiveKind::from_file_name("x.dmg"), None);
    }

    #[test]
    fn sanitize_rejects_escapes() {
        assert!(sanitized_relative(Path::new("../evil")).is_none());
        assert!(sanitized_relative(Path::new("/etc/passwd")).is_none());
        assert_eq!(
            sanitized_relative(Path::new("./assets/x.svg")),
            Some(PathBuf::from("assets/x.svg"))
        );
    }

    #[test]
    fn tar_gz_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let archive_path = root.path().join("a.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(
                File::create(&archive_path).unwrap(),
                flate2::Compression::fast(),
            );
            let mut builder = tar::Builder::new(gz);
            let data = b"binary";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, bin_name(), &data[..])
                .unwrap();
            let asset = b"svg";
            let mut header = tar::Header::new_gnu();
            header.set_size(asset.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "assets/icons/a.svg", &asset[..])
                .unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let out = root.path().join("out");
        fs::create_dir_all(&out).unwrap();
        extract(ArchiveKind::TarGz, &archive_path, &out).unwrap();
        assert_eq!(fs::read(out.join(bin_name())).unwrap(), b"binary");
        assert!(out.join("assets/icons/a.svg").is_file());
        let (bin, root_dir) = find_binary(&out).unwrap();
        assert_eq!(bin, out.join(bin_name()));
        assert_eq!(root_dir, out);
    }

    #[test]
    fn zip_round_trip_with_nested_folder() {
        let root = tempfile::tempdir().unwrap();
        let archive_path = root.path().join("a.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&archive_path).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file(format!("duckx/{}", bin_name()), opts)
                .unwrap();
            zip.write_all(b"binary").unwrap();
            zip.start_file("duckx/assets/a.txt", opts).unwrap();
            zip.write_all(b"asset").unwrap();
            zip.start_file("../escape.txt", opts).unwrap();
            zip.write_all(b"nope").unwrap();
            zip.finish().unwrap();
        }
        let out = root.path().join("out");
        fs::create_dir_all(&out).unwrap();
        extract(ArchiveKind::Zip, &archive_path, &out).unwrap();
        assert!(!root.path().join("escape.txt").exists());
        let (bin, payload) = find_binary(&out).unwrap();
        assert_eq!(bin, out.join("duckx").join(bin_name()));
        assert!(payload.join("assets/a.txt").is_file());
    }

    #[test]
    fn find_binary_accepts_cargo_binary_name() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join(executable_file_name("duckx-app-desktop")),
            b"x",
        )
        .unwrap();
        assert!(find_binary(root.path()).is_some());
    }
}

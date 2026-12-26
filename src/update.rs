//! Looks for a newer version on GitHub and downloads it. Only after a click, and it sends
//! nothing about the user or the PC.

use crate::install;
use std::{ffi::c_void, fs, path::PathBuf};
use windows::{
    Data::Json::JsonObject,
    Win32::{Networking::WinHttp::*, Security::Cryptography::*},
    core::{HSTRING, PCWSTR, h, w},
};

const HOST: PCWSTR = w!("api.github.com");
const LATEST: &str = "/repos/YeahMah/WhyLag/releases/latest";
const FILE_HOST: PCWSTR = w!("github.com");
const FILES: &str = "https://github.com/YeahMah/WhyLag/releases/download/";
/// The program is about 1 MB. Anything much larger is not it.
const LARGEST: usize = 50 << 20;

const NO_ANSWER: &str = "GitHub did not answer. Check your internet and try again.";
const NO_FILE: &str = "The newest version cannot be downloaded right now. Try again later.";
const DAMAGED: &str = "The download was damaged, so nothing was changed. Try again.";
const NOT_SAVED: &str = "The download could not be saved, so nothing was changed.";

/// Everything that can go wrong here.
pub const FAILURES: [&str; 4] = [NO_ANSWER, NO_FILE, DAMAGED, NOT_SAVED];

/// A newer version.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Release {
    pub version: String,
    /// Where the file is on github.com, without the name of the server.
    pub path: String,
    /// SHA-256 of the file, as GitHub knows it.
    pub hash: String,
}

/// What came out of looking or downloading.
pub enum Found {
    Latest,
    Newer(Release),
    Downloaded(PathBuf),
    Failed(&'static str),
}

pub fn look() -> Found {
    let Some(text) = get(HOST, LATEST).and_then(|b| String::from_utf8(b).ok()) else {
        return Found::Failed(NO_ANSWER);
    };
    match newest(&text) {
        Some((version, _)) if !install::is_newer(&version) => Found::Latest,
        Some((version, Some((path, hash)))) => Found::Newer(Release { version, path, hash }),
        _ => Found::Failed(NO_FILE),
    }
}

/// Saves the new version next to the installed program. It is only used if it is exactly the
/// file that GitHub describes.
pub fn download(release: &Release) -> Found {
    let Some(file) = get(FILE_HOST, &release.path) else {
        return Found::Failed(NO_ANSWER);
    };
    if sha256(&file).is_none_or(|hash| !hash.eq_ignore_ascii_case(&release.hash)) {
        return Found::Failed(DAMAGED);
    }
    let save = || {
        let to = install::downloaded()?;
        fs::create_dir_all(to.parent()?).ok()?;
        fs::write(&to, &file).ok()?;
        Some(to)
    };
    save().map_or(Found::Failed(NOT_SAVED), Found::Downloaded)
}

/// The version in GitHub's answer, and the path and hash of its program.
fn newest(text: &str) -> Option<(String, Option<(String, String)>)> {
    let release = JsonObject::Parse(&HSTRING::from(text)).ok()?;
    let tag = release.GetNamedString(h!("tag_name")).ok()?.to_string();
    let version = tag.strip_prefix('v').unwrap_or(&tag);
    if !version.split('.').all(|part| part.parse::<u32>().is_ok()) {
        return None;
    }
    let files = release.GetNamedArray(h!("assets")).ok()?;
    let program = (0..files.Size().ok()?).find_map(|i| {
        let file = files.GetObjectAt(i).ok()?;
        let text = |name| Some(file.GetNamedString(name).ok()?.to_string());
        let address = text(h!("browser_download_url"))?;
        if !address.starts_with(FILES) || !address.ends_with(".exe") {
            return None;
        }
        let path = address.strip_prefix("https://github.com")?.to_string();
        let hash = text(h!("digest"))?.strip_prefix("sha256:")?.to_string();
        Some((path, hash))
    });
    Some((version.into(), program))
}

fn sha256(data: &[u8]) -> Option<String> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.ok().ok()?;
    Some(hash.iter().map(|b| format!("{b:02x}")).collect())
}

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Option<Self> {
        (!handle.is_null()).then_some(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Loads something over HTTPS. Windows checks the certificate, follows GitHub to where it
/// keeps its files, and never goes on without encryption.
fn get(host: PCWSTR, path: &str) -> Option<Vec<u8>> {
    const HTTPS: u16 = 443;
    let path = HSTRING::from(path);
    unsafe {
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(w!("WhyLag"), proxy, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 15_000).ok()?;
        let server = Handle::new(WinHttpConnect(session.0, host, HTTPS, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &path,
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;

        let (mut status, mut size, mut index) = (0u32, 4u32, 0u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let to = Some(&mut status as *mut u32 as _);
        WinHttpQueryHeaders(request.0, what, None, to, &mut size, &mut index).ok()?;
        if status != 200 {
            return None;
        }
        let (mut all, mut part) = (Vec::new(), vec![0u8; 64 << 10]);
        loop {
            let mut read = 0;
            WinHttpReadData(request.0, part.as_mut_ptr() as _, part.len() as u32, &mut read).ok()?;
            if read == 0 {
                return Some(all);
            }
            all.extend_from_slice(&part[..read as usize]);
            if all.len() > LARGEST {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, address: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","body":"\"tag_name\":\"v99\"","assets":[
            {{"browser_download_url":"{FILES}v2.1/notes.txt","digest":null}},
            {{"browser_download_url":"{address}","digest":{digest}}}]}}"#
        )
    }

    #[test]
    fn reads_the_answer_of_github() {
        let good = format!("{FILES}v2.1/WhyLag-2.1.exe");
        let (version, file) = newest(&answer("v2.1", &good, r#""sha256:ab12""#)).unwrap();
        assert_eq!(version, "2.1");
        let path = "/YeahMah/WhyLag/releases/download/v2.1/WhyLag-2.1.exe";
        assert_eq!(file, Some((path.into(), "ab12".into())));
    }

    #[test]
    fn takes_no_file_from_elsewhere_or_without_a_hash() {
        let other = "https://example.com/WhyLag-2.1.exe";
        assert_eq!(newest(&answer("v2.1", other, r#""sha256:ab12""#)).unwrap().1, None);
        let good = format!("{FILES}v2.1/WhyLag-2.1.exe");
        assert_eq!(newest(&answer("v2.1", &good, "null")).unwrap().1, None);
        assert_eq!(newest(&answer("latest", &good, r#""sha256:ab12""#)), None);
        assert_eq!(newest("<html>"), None);
    }

    #[test]
    fn hashes_like_everyone_else() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256(b"abc").as_deref(), Some(abc));
    }

    /// Needs the internet: cargo test --lib -- --ignored
    #[test]
    #[ignore]
    fn the_published_file_can_be_downloaded() {
        let text = String::from_utf8(get(HOST, LATEST).unwrap()).unwrap();
        let (_, file) = newest(&text).unwrap();
        let (path, hash) = file.unwrap();
        assert_eq!(sha256(&get(FILE_HOST, &path).unwrap()), Some(hash));
    }
}

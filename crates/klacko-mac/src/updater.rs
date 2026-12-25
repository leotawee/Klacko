//! Self-update: find the newest release, download it, verify its signature and install it over the
//! running bundle. Blocking calls: run off the main thread. A release installs only when its zip
//! carries a signature from the release key, so a stolen GitHub account cannot ship code.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{
    NSArray, NSData, NSDictionary, NSFileManager, NSFileManagerItemReplacementOptions,
    NSJSONReadingOptions, NSJSONSerialization, NSPropertyListReadOptions,
    NSPropertyListSerialization, NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURL,
};

use crate::net;

const LATEST: &str = "https://api.github.com/repos/leotawee/Klacko/releases/latest";

/// A newer release: its version and the download URLs of its zip and signature.
pub struct Release {
    pub version: String,
    pub zip: String,
    pub signature: String,
}

/// The result of comparing the newest release with the running bundle.
pub enum Answer {
    Failed,
    Current,
    Newer(Release),
}

/// A JSON object. A release document is one; any other top-level value is not a release.
type Object = NSDictionary;

/// Parses a JSON document with `NSJSONSerialization`; `None` when it is not valid JSON.
fn json(body: &[u8]) -> Option<Retained<AnyObject>> {
    let data = NSData::with_bytes(body);
    NSJSONSerialization::JSONObjectWithData_options_error(&data, NSJSONReadingOptions::empty()).ok()
}

/// The value under `key` of a JSON object, or `None` when absent.
fn field(object: &Object, key: &str) -> Option<Retained<AnyObject>> {
    let key: Retained<NSString> = NSString::from_str(key);
    object.objectForKey(&key)
}

/// The string under `key`, or `None` when absent or not a string.
fn text(object: &Object, key: &str) -> Option<String> {
    field(object, key)?
        .downcast::<NSString>()
        .ok()
        .map(|s| s.to_string())
}

/// `CFBundleIdentifier` and `CFBundleVersion` of the bundle at `app`.
fn bundle_info(app: &Path) -> Option<(String, String)> {
    let plist = NSString::from_str(&app.join("Contents/Info.plist").to_string_lossy());
    let data = NSData::dataWithContentsOfFile(&plist)?;
    // SAFETY: a null `format` is allowed; `data` outlives the call and the plist is read-only.
    let dict = unsafe {
        NSPropertyListSerialization::propertyListWithData_options_format_error(
            &data,
            NSPropertyListReadOptions::empty(),
            ptr::null_mut(),
        )
    }
    .ok()?
    .downcast::<Object>()
    .ok()?;
    Some((
        text(&dict, "CFBundleIdentifier")?,
        text(&dict, "CFBundleVersion")?,
    ))
}

/// The download URL of the first asset whose name ends with `suffix`. `None` when an asset is not
/// an object, when a name or URL is missing or not a string, or when no asset matches.
fn asset(assets: &NSArray<AnyObject>, suffix: &str) -> Option<String> {
    for asset in assets.iter() {
        let object = asset.downcast_ref::<Object>()?;
        if text(object, "name")?.ends_with(suffix) {
            return text(object, "browser_download_url");
        }
    }
    None
}

/// Compares the newest GitHub release with the bundle at `app`.
pub fn check(app: &Path) -> Answer {
    let Some(reply) = net::get(LATEST, 15.0) else {
        return Answer::Failed;
    };
    if reply.status != 200 {
        return Answer::Failed;
    }
    let Some(current) = bundle_info(app).map(|(_, version)| version) else {
        return Answer::Failed;
    };
    parse_latest(&reply.body, &current)
}

/// Compares a `releases/latest` body with `current`, the running version.
fn parse_latest(body: &[u8], current: &str) -> Answer {
    let Some(release) = json(body).and_then(|value| value.downcast::<Object>().ok()) else {
        return Answer::Failed;
    };
    let Some(tag) = text(&release, "tag_name").filter(|tag| tag.starts_with('v')) else {
        return Answer::Failed;
    };
    let Some(assets) =
        field(&release, "assets").and_then(|a| a.downcast::<NSArray<AnyObject>>().ok())
    else {
        return Answer::Failed;
    };
    let version = tag[1..].to_string();
    if !klacko_core::update::newer(&version, current) {
        return Answer::Current;
    }
    let (Some(zip), Some(signature)) = (asset(&assets, ".zip"), asset(&assets, ".zip.sig")) else {
        return Answer::Failed;
    };
    Answer::Newer(Release {
        version,
        zip,
        signature,
    })
}

/// Downloads `url` within 15 s; `None` unless the server answers 200.
pub fn download(url: &str) -> Option<Vec<u8>> {
    let reply = net::get(url, 15.0)?;
    (reply.status == 200).then_some(reply.body)
}

/// The `NSItemReplacementDirectory` on the same volume as `app`, so the final swap is atomic.
fn item_replacement_dir(app: &Path) -> Option<PathBuf> {
    let app_url = file_url(app);
    let dir = NSFileManager::defaultManager()
        .URLForDirectory_inDomain_appropriateForURL_create_error(
            NSSearchPathDirectory::ItemReplacementDirectory,
            NSSearchPathDomainMask::UserDomainMask,
            Some(&*app_url),
            true,
        )
        .ok()?;
    dir.path().map(|path| PathBuf::from(path.to_string()))
}

/// `file://` URL for a local path.
fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

/// Runs `tool` with `args` and reports whether it exited 0.
fn run(tool: &str, args: &[&str]) -> bool {
    Command::new(tool)
        .args(args)
        .status()
        .is_ok_and(|status| status.success())
}

/// Replaces `app` with `fresh` in one step: `replaceItemAtURL:withItemAtURL:`.
fn replace(app: &Path, fresh: &Path) -> bool {
    let (app_url, fresh_url) = (file_url(app), file_url(fresh));
    NSFileManager::defaultManager()
        .replaceItemAtURL_withItemAtURL_backupItemName_options_resultingItemURL_error(
            &app_url,
            &fresh_url,
            None,
            NSFileManagerItemReplacementOptions::empty(),
            None,
        )
        .is_ok()
}

/// Installs a signed release over `app`. Nothing changes unless the signature, the bundle id, a
/// strictly newer version and the code seal all check out.
pub fn install(zip: &[u8], signature: &[u8], app: &Path) -> bool {
    install_with_key(&klacko_core::update::UPDATE_KEY, zip, signature, app)
}

/// [`install`] checked against `key` instead of the built-in release key.
fn install_with_key(key: &[u8; 32], zip: &[u8], signature: &[u8], app: &Path) -> bool {
    if !klacko_core::update::signed_with(key, zip, signature) {
        return false;
    }
    let Some(work) = item_replacement_dir(app) else {
        return false;
    };
    unpack_and_replace(zip, app, &work)
}

/// Unpacks `zip` into `work`, checks the fresh bundle against the bundle at `app` and replaces
/// `app` with it. `work` is removed on every path, success or failure.
fn unpack_and_replace(zip: &[u8], app: &Path, work: &Path) -> bool {
    let installed = stage_and_replace(zip, app, work);
    let _ = fs::remove_dir_all(work);
    installed
}

fn stage_and_replace(zip: &[u8], app: &Path, work: &Path) -> bool {
    let Some(old) = bundle_info(app) else {
        return false;
    };
    let archive = work.join("update.zip");
    let fresh = work.join("Klacko.app");
    if fs::write(&archive, zip).is_err() {
        return false;
    }
    let (archive_s, work_s) = (archive.to_string_lossy(), work.to_string_lossy());
    if !run("/usr/bin/ditto", &["-x", "-k", &archive_s, &work_s]) {
        return false;
    }
    let Some(new) = bundle_info(&fresh) else {
        return false;
    };
    if new.0 != old.0 || !klacko_core::update::newer(&new.1, &old.1) {
        return false;
    }
    let fresh_s = fresh.to_string_lossy();
    run(
        "/usr/bin/codesign",
        &["--verify", "--deep", "--strict", &fresh_s],
    ) && replace(app, &fresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::Read;

    /// A throwaway directory under the system temp dir, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let dir =
                std::env::temp_dir().join(format!("klacko-updater-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create the scratch directory");
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const ID: &str = "io.github.vactuzx-dot.thock.test";

    /// Writes an ad-hoc signed `Klacko.app` with the given id and version under `root`.
    fn make_bundle(root: &Path, id: &str, version: &str) -> PathBuf {
        let app = root.join("Klacko.app");
        let contents = app.join("Contents");
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n\
             <key>CFBundleIdentifier</key><string>{id}</string>\n\
             <key>CFBundleExecutable</key><string>Klacko</string>\n\
             <key>CFBundlePackageType</key><string>APPL</string>\n\
             <key>CFBundleVersion</key><string>{version}</string>\n\
             <key>CFBundleShortVersionString</key><string>{version}</string>\n\
             </dict></plist>\n"
        );
        fs::write(contents.join("Info.plist"), plist).unwrap();
        // A system Mach-O binary, so codesign has a real executable to seal.
        fs::copy("/usr/bin/true", contents.join("MacOS/Klacko")).unwrap();
        sign(&app);
        app
    }

    fn sign(app: &Path) {
        let status = Command::new("/usr/bin/codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(app)
            .status()
            .expect("run codesign");
        assert!(status.success(), "ad-hoc signing the fixture failed");
    }

    /// Zips `app` the way a release does: `ditto -c -k --keepParent`.
    fn zip_bundle(app: &Path, zip: &Path) -> Vec<u8> {
        let status = Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(app)
            .arg(zip)
            .status()
            .expect("run ditto");
        assert!(status.success(), "zipping the fixture failed");
        fs::read(zip).unwrap()
    }

    /// Every file under a bundle with its bytes, sorted, to compare it before and after.
    type Tree = Vec<(PathBuf, Vec<u8>)>;

    fn snapshot(dir: &Path) -> Tree {
        fn walk(dir: &Path, out: &mut Tree) {
            let mut entries: Vec<_> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.push((path.clone(), fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, &mut out);
        out
    }

    /// A signing key from OS entropy, standing in for the release key.
    fn generated_key() -> SigningKey {
        let mut seed = [0u8; 32];
        fs::File::open("/dev/urandom")
            .unwrap()
            .read_exact(&mut seed)
            .unwrap();
        SigningKey::from_bytes(&seed)
    }

    /// Installs a fresh bundle (`id`, `version`) zipped and signed by `signed_by` over an installed
    /// 0.0.1 bundle, checking the zip against `verify_key`. `tamper` changes the fresh bundle after
    /// it is signed. Returns the outcome and the installed bundle's bytes before and after.
    fn install_case(
        scratch: &Scratch,
        signed_by: &SigningKey,
        verify_key: &[u8; 32],
        id: &str,
        version: &str,
        tamper: impl FnOnce(&Path),
    ) -> (bool, Tree, Tree) {
        let installed_dir = scratch.0.join("installed");
        let fresh_dir = scratch.0.join("fresh");
        fs::create_dir_all(&installed_dir).unwrap();
        fs::create_dir_all(&fresh_dir).unwrap();
        let old = make_bundle(&installed_dir, ID, "0.0.1");
        let fresh = make_bundle(&fresh_dir, id, version);
        tamper(&fresh);
        let zip = zip_bundle(&fresh, &scratch.0.join("update.zip"));
        let signature = signed_by.sign(&zip).to_bytes();
        let before = snapshot(&old);
        let ok = install_with_key(verify_key, &zip, &signature, &old);
        (ok, before, snapshot(&old))
    }

    fn version_of(app: &Path) -> String {
        bundle_info(app).expect("the bundle has an Info.plist").1
    }

    #[test]
    fn installs_newer_release_signed_by_release_key() {
        let scratch = Scratch::new("install");
        let key = generated_key();
        let (ok, _, _) = install_case(
            &scratch,
            &key,
            &key.verifying_key().to_bytes(),
            ID,
            "0.0.2",
            |_| {},
        );
        assert!(
            ok,
            "a newer, same-id bundle signed by the release key must install"
        );
        assert_eq!(version_of(&scratch.0.join("installed/Klacko.app")), "0.0.2");
    }

    #[test]
    fn refuses_zip_not_signed_by_release_key() {
        let scratch = Scratch::new("signer");
        let release = generated_key();
        let stranger = generated_key();
        let (ok, before, after) = install_case(
            &scratch,
            &stranger,
            &release.verifying_key().to_bytes(),
            ID,
            "0.0.2",
            |_| {},
        );
        assert!(!ok, "a zip signed by another key must be refused");
        assert_eq!(before, after, "the installed bundle is byte-identical");
    }

    #[test]
    fn refuses_other_bundle_id() {
        let scratch = Scratch::new("wrong-id");
        let key = generated_key();
        let (ok, before, after) = install_case(
            &scratch,
            &key,
            &key.verifying_key().to_bytes(),
            "com.example.other",
            "0.0.2",
            |_| {},
        );
        assert!(!ok);
        assert_eq!(before, after);
    }

    #[test]
    fn refuses_older_version() {
        let scratch = Scratch::new("older");
        let key = generated_key();
        let (ok, before, after) = install_case(
            &scratch,
            &key,
            &key.verifying_key().to_bytes(),
            ID,
            "0.0.0",
            |_| {},
        );
        assert!(!ok);
        assert_eq!(before, after);
    }

    #[test]
    fn refuses_equal_version() {
        let scratch = Scratch::new("equal");
        let key = generated_key();
        let (ok, before, after) = install_case(
            &scratch,
            &key,
            &key.verifying_key().to_bytes(),
            ID,
            "0.0.1",
            |_| {},
        );
        assert!(!ok);
        assert_eq!(before, after);
    }

    #[test]
    fn refuses_broken_code_seal() {
        let scratch = Scratch::new("broken-seal");
        let key = generated_key();
        let (ok, before, after) = install_case(
            &scratch,
            &key,
            &key.verifying_key().to_bytes(),
            ID,
            "0.0.2",
            |app| {
                // Changing the executable after signing breaks the code seal, not the release signature.
                let binary = app.join("Contents/MacOS/Klacko");
                let mut bytes = fs::read(&binary).unwrap();
                bytes.extend_from_slice(b"tampered");
                fs::write(&binary, bytes).unwrap();
            },
        );
        assert!(
            !ok,
            "a bundle whose code seal no longer matches must be refused"
        );
        assert_eq!(before, after);
    }

    #[test]
    fn work_directory_is_removed_when_the_bundle_is_refused() {
        let scratch = Scratch::new("work-dir");
        let installed = make_bundle(&scratch.0.join("installed"), ID, "0.0.1");
        let fresh = make_bundle(&scratch.0.join("fresh"), "com.example.other", "0.0.2");
        let zip = zip_bundle(&fresh, &scratch.0.join("update.zip"));
        let work = scratch.0.join("work");
        fs::create_dir_all(&work).unwrap();
        assert!(!unpack_and_replace(&zip, &installed, &work));
        assert!(!work.exists());
    }

    /// A `releases/latest` body for `tag` carrying the zip and its signature.
    fn release_body(tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"Klacko.zip","browser_download_url":"https://example.test/Klacko.zip"}},{{"name":"Klacko.zip.sig","browser_download_url":"https://example.test/Klacko.zip.sig"}}]}}"#
        )
    }

    fn outcome(body: &str) -> Answer {
        parse_latest(body.as_bytes(), "0.0.1")
    }

    #[test]
    fn newer_release_offers_zip_and_signature_urls() {
        match outcome(&release_body("v0.0.2")) {
            Answer::Newer(release) => {
                assert_eq!(release.version, "0.0.2");
                assert_eq!(release.zip, "https://example.test/Klacko.zip");
                assert_eq!(release.signature, "https://example.test/Klacko.zip.sig");
            }
            _ => panic!("a newer release must be offered"),
        }
    }

    #[test]
    fn release_not_newer_than_installed_is_current() {
        assert!(matches!(outcome(&release_body("v0.0.1")), Answer::Current));
        assert!(matches!(outcome(&release_body("v0.0.0")), Answer::Current));
    }

    #[test]
    fn bodies_that_are_not_a_release_object_fail() {
        for body in [
            "",
            "{",
            "null",
            "2",
            "\"v0.0.2\"",
            "[{\"tag_name\":\"v0.0.2\"}]",
        ] {
            assert!(matches!(outcome(body), Answer::Failed), "{body:?}");
        }
    }

    #[test]
    fn assets_that_are_not_a_list_of_objects_fail() {
        for body in [
            r#"{"tag_name":"v0.0.2","assets":"Klacko.zip"}"#,
            r#"{"tag_name":"v0.0.2","assets":{"name":"Klacko.zip"}}"#,
            r#"{"tag_name":"v0.0.2","assets":["Klacko.zip","Klacko.zip.sig"]}"#,
            r#"{"tag_name":"v0.0.2","assets":[null]}"#,
        ] {
            assert!(matches!(outcome(body), Answer::Failed), "{body}");
        }
    }

    #[test]
    fn fields_of_the_wrong_type_fail() {
        for body in [
            r#"{"tag_name":2,"assets":[]}"#,
            r#"{"tag_name":"v0.0.2","assets":[{"name":1,"browser_download_url":"u"},{"name":"Klacko.zip.sig","browser_download_url":"s"}]}"#,
            r#"{"tag_name":"v0.0.2","assets":[{"name":"Klacko.zip","browser_download_url":3},{"name":"Klacko.zip.sig","browser_download_url":"s"}]}"#,
        ] {
            assert!(matches!(outcome(body), Answer::Failed), "{body}");
        }
    }
}

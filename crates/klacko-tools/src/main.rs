//! Dev/CI signing tool for Klacko updates. It reads and writes the raw 32-byte seed key file
//! and the raw 64-byte `.sig` format, and adds `verify <file> <sig>`.

use std::env;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signer, SigningKey};

const USAGE: &str = "usage: klacko-tools keygen | sign <file> | verify <file> <sig>";

fn key_path() -> io::Result<PathBuf> {
    let home = env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(PathBuf::from(home).join(".config/thock/update.key"))
}

/// 32 random bytes from the kernel CSPRNG.
fn random_seed() -> io::Result<[u8; 32]> {
    let mut seed = [0u8; 32];
    File::open("/dev/urandom")?.read_exact(&mut seed)?;
    Ok(seed)
}

/// Reads the raw 32-byte seed and rejects any other length.
fn load_key(path: &Path) -> io::Result<SigningKey> {
    let bytes = fs::read(path)?;
    let seed: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("key file must be 32 bytes, got {}", bytes.len()),
        )
    })?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Creates the key if absent, then returns the base64 public key.
fn keygen_at(path: &Path) -> io::Result<String> {
    if !path.exists() {
        if let Some(dir) = path.parent() {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let seed = random_seed()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(&seed)?;
    }
    let key = load_key(path)?;
    Ok(STANDARD.encode(key.verifying_key().to_bytes()))
}

/// Writes the raw 64-byte signature of `file`'s bytes to `<file>.sig`.
fn sign_at(key_file: &Path, file: &Path) -> io::Result<PathBuf> {
    let key = load_key(key_file)?;
    let signature = key.sign(&fs::read(file)?);
    let mut out = file.as_os_str().to_owned();
    out.push(".sig");
    let out = PathBuf::from(out);
    fs::write(&out, signature.to_bytes())?;
    Ok(out)
}

/// Checks `sig` over `file` against the published `UPDATE_KEY`.
fn verify_files(file: &Path, sig: &Path) -> io::Result<bool> {
    let data = fs::read(file)?;
    let signature = fs::read(sig)?;
    Ok(klacko_core::update::signed(&data, &signature))
}

fn run(args: &[String]) -> io::Result<ExitCode> {
    let Some((cmd, rest)) = args.split_first() else {
        println!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match (cmd.as_str(), rest) {
        ("keygen", _) => {
            println!("{}", keygen_at(&key_path()?)?);
            Ok(ExitCode::SUCCESS)
        }
        ("sign", [file]) => {
            sign_at(&key_path()?, Path::new(file))?;
            Ok(ExitCode::SUCCESS)
        }
        ("verify", [file, sig]) => {
            if verify_files(Path::new(file), Path::new(sig))? {
                println!("signature valid");
                Ok(ExitCode::SUCCESS)
            } else {
                println!("signature INVALID");
                Ok(ExitCode::from(1))
            }
        }
        _ => {
            println!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("klacko-tools: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("klacko-tools-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn keygen_creates_key_then_never_overwrites() {
        let dir = temp_dir("keygen");
        let key = dir.join("sub/update.key");
        let first = keygen_at(&key).unwrap();
        assert_eq!(fs::read(&key).unwrap().len(), 32);
        assert_eq!(keygen_at(&key).unwrap(), first);
        assert_eq!(STANDARD.decode(&first).unwrap().len(), 32);
    }

    #[test]
    fn sign_round_trips_and_rejects_tampering() {
        let dir = temp_dir("sign");
        let key = dir.join("update.key");
        let public = keygen_at(&key).unwrap();
        let file = dir.join("Klacko-0.0.0.zip");
        fs::write(&file, b"payload").unwrap();

        let sig_path = sign_at(&key, &file).unwrap();
        assert_eq!(sig_path, dir.join("Klacko-0.0.0.zip.sig"));
        let sig_bytes: [u8; 64] = fs::read(&sig_path).unwrap().try_into().unwrap();
        let sig = Signature::from_bytes(&sig_bytes);

        let pub_bytes: [u8; 32] = STANDARD.decode(public).unwrap().try_into().unwrap();
        let verifying = VerifyingKey::from_bytes(&pub_bytes).unwrap();
        assert!(verifying.verify(b"payload", &sig).is_ok());
        assert!(verifying.verify(b"payloaD", &sig).is_err());
    }

    #[test]
    fn load_key_rejects_wrong_length() {
        let dir = temp_dir("badlen");
        let key = dir.join("update.key");
        fs::write(&key, [0u8; 31]).unwrap();
        assert!(load_key(&key).is_err());
    }
}

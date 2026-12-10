//! Kernel and shell swaps (F9-04): the modules to stage, their test
//! receipts and signatures, and the port calls that stage them.

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use sha2::Digest;

use crate::{Dream, Error, dream_bin, post_to};

/// The secret seed of the key that signs the test suite's shells. A debug
/// `dream` trusts its public half (`TEST_RELEASE_KEY` in
/// `crates/dream/src/swap.rs`); a release build does not. It is the
/// SHA-256 of `dream test release key`.
pub const TEST_RELEASE_SEED: &str =
    "7a11021ab761fe0da056c62017c8e9670d90c986c0311c3d2d5cd471146feb74";

fn target() -> PathBuf {
    dream_bin()
        .parent()
        .and_then(Path::parent)
        .expect("dream is in <target>/debug")
        .to_path_buf()
}

fn built(file: &str) -> PathBuf {
    target()
        .join("wasm")
        .join("wasm32-unknown-unknown")
        .join("release")
        .join(file)
}

/// The kernel that `cargo build -p dream` built, the same as the built-in
/// one.
pub fn built_kernel() -> PathBuf {
    built("dream_kernel.wasm")
}

/// The shell that `cargo build -p dream` built, the same as the built-in
/// one.
pub fn built_shell() -> PathBuf {
    built("drsh.wasm")
}

/// Build the test fixture kernel `name` (the cargo feature
/// `fixture-<name>` of dream-kernel: `small-files`, `old-abi`, `diverge`,
/// `unhealthy`, `host-calls` or `bad-migrate`) into
/// `target/fixtures/<name>`, and give its path.
pub fn fixture_kernel(name: &str) -> Result<PathBuf, Error> {
    fixture("dream-kernel", name, "-Clink-arg=--export=__stack_pointer")
}

/// Build the test fixture shell `name` (the cargo feature
/// `fixture-<name>` of drsh: `marked`, whose `version` says so) into
/// `target/fixtures/<name>`, and give its path.
pub fn fixture_shell(name: &str) -> Result<PathBuf, Error> {
    fixture(
        "drsh",
        name,
        "-Clink-arg=--export=__stack_pointer\x1f-Clink-arg=-zstack-size=8388608",
    )
}

fn fixture(krate: &str, name: &str, flags: &str) -> Result<PathBuf, Error> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let dir = target().join("fixtures").join(name);
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .current_dir(&root)
        .args([
            "rustc",
            "--quiet",
            "--locked",
            "--release",
            "--lib",
            "--target",
            "wasm32-unknown-unknown",
            "--crate-type",
            "cdylib",
            "-p",
            krate,
            "--features",
        ])
        .arg(format!("fixture-{name}"))
        .arg("--target-dir")
        .arg(&dir)
        .env("CARGO_ENCODED_RUSTFLAGS", flags)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET")
        .status()
        .map_err(|e| Error::new(format!("cannot run cargo for the fixture {name}: {e}")))?;
    if !status.success() {
        return Err(Error::new(format!(
            "cannot build the fixture {name} of {krate}"
        )));
    }
    Ok(dir
        .join("wasm32-unknown-unknown")
        .join("release")
        .join(format!("{}.wasm", krate.replace('-', "_"))))
}

/// The SHA-256 of `bytes`, in hex.
pub fn sha256(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A passing test receipt for the `module` (`kernel` or `shell`) `bytes`,
/// as `just kernel-release` writes one: the e2e suite and the ABI golden
/// tests of 1.0, 1.1 and 1.2 passed.
pub fn receipt(module: &str, bytes: &[u8]) -> Value {
    json!({
        "format": "dream-receipt/1",
        "module": module,
        "sha256": sha256(bytes),
        "host_calls": "1.0",
        "golden": { "1.0": "pass", "1.1": "pass", "1.2": "pass" },
        "suite": { "result": "pass", "passed": 1, "failed": 0 },
    })
}

/// The test suite's release signature of `bytes`.
pub fn sign(bytes: &[u8]) -> Vec<u8> {
    let seed: Vec<u8> = (0..TEST_RELEASE_SEED.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(&TEST_RELEASE_SEED[i..i + 2], 16).ok())
        .collect();
    let seed: [u8; 32] = seed.try_into().expect("the seed is 32 bytes");
    SigningKey::from_bytes(&seed)
        .sign(bytes)
        .to_bytes()
        .to_vec()
}

/// `bytes` in base64.
pub fn base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Call `method` with `params` on `/rpc` of the Dream at `url` with the
/// `token` and the administrator key `admin`, if given; give the JSON-RPC
/// response. It needs no `Dream`, so another thread can call it.
pub fn rpc_at(
    url: &str,
    token: &str,
    admin: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, Error> {
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let auth = format!("Bearer {token}");
    let mut headers = vec![
        ("Authorization", auth.as_str()),
        ("Content-Type", "application/json"),
    ];
    if let Some(key) = admin {
        headers.push(("Dream-Admin", key));
    }
    let response = post_to(url, "/rpc", &headers, &call.to_string())?;
    if response.status != 200 {
        return Err(Error::new(format!(
            "{method}: HTTP {} {}",
            response.status, response.body
        )));
    }
    response.json()
}

impl Dream {
    /// The administrator key, `DREAM_HOME/admin`.
    pub fn admin_key(&self) -> Result<String, Error> {
        let path = self.home().join("admin");
        let text = std::fs::read_to_string(&path)
            .map_err(|e| Error::new(format!("cannot read {}: {e}", path.display())))?;
        Ok(text.trim().to_owned())
    }

    /// Call `method` with `params` on `/rpc` with the token and, if
    /// `admin`, the administrator key; give the JSON-RPC response.
    pub fn rpc_as(&self, admin: bool, method: &str, params: Value) -> Result<Value, Error> {
        let key = self.admin_key()?;
        rpc_at(
            self.url(),
            &self.token()?,
            admin.then_some(key.as_str()),
            method,
            params,
        )
    }

    /// Stage `params` with `kernel.stage` as the administrator.
    pub fn stage(&self, params: Value) -> Result<Value, Error> {
        self.rpc_as(true, "kernel.stage", params)
    }

    /// `kernel.status`: its `value`.
    pub fn kernel_status(&self) -> Result<Value, Error> {
        let reply = self.rpc_as(false, "kernel.status", json!({}))?;
        match reply.get("error") {
            Some(error) => Err(Error::new(format!("kernel.status: {error}"))),
            None => Ok(reply["result"]["value"].clone()),
        }
    }
}

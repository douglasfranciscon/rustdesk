//! CUSTOM BRANDING: remote update, asked by the API in the heartbeat's reply
//! (`"atualizar": true`), by a button in the portal or by a minimum build the
//! API enforces (Douglas, 08/12/2026). Windows only, the installed app only.
//!
//! The service process runs as SYSTEM, so it can install without anyone at the
//! machine - the same way BR Backup's service already does it by hand. The API
//! can only say "update": what is downloaded and run is fixed here, never sent.
//!  - The file comes from the fixed S3 address of this build's platform and
//!    brand, the same file the site offers.
//!  - It runs only when Windows says its Authenticode signature is valid, for
//!    code signing, and the signer carries BR PROJ's CNPJ. Pinned to the CNPJ,
//!    not to the certificate, so a renewed certificate needs no new build.
//!  - Never during a session, incoming or outgoing; checked again after the
//!    download.
//!  - One attempt every 6 hours at most. A file that installed is not run
//!    again, and one that failed (the build did not change) is retried up to 3
//!    times, so an old file in S3 cannot loop.

use hbb_common::{bail, config, log, ResultType};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const S3_FOLDER: &str = "https://brprojbackupapp.s3.sa-east-1.amazonaws.com/BRRemote/";
const SIGNER_CNPJ: &str = "SERIALNUMBER=15.470.523/0001-79";
const CODE_SIGNING_EKU: &str = "1.3.6.1.5.5.7.3.3";
const RETRY_AFTER_SECS: u64 = 6 * 3600;
const MAX_TRIES: u32 = 3;
const STATUS_AT: &str = "br-remote-update-at";
const STATUS_SHA: &str = "br-remote-update-sha";
const STATUS_DIR: &str = "br-remote-update-dir";
const DIR_PREFIX: &str = "BRRemote-update-";

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The heartbeat's reply asked for an update. Returns at once; the work runs on
/// its own thread, one at a time.
pub fn request() {
    if crate::common::is_support_copy() || !is_installed_copy() {
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = run() {
            log::error!("remote update: {}", e);
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

/// This process is the installed BRRemote.exe, not a portable run.
fn is_installed_copy() -> bool {
    if !crate::platform::is_installed() {
        return false;
    }
    let (_, _, _, exe) = crate::platform::get_install_info();
    match std::env::current_exe() {
        Ok(cur) => cur.to_string_lossy().eq_ignore_ascii_case(&exe),
        Err(_) => false,
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The file the site offers for this build: 64-bit Flutter or 32-bit Sciter,
/// with the brand's suffix.
fn download_url() -> String {
    let brand = crate::brand::BRAND_FOLDER;
    let suffix = if brand.is_empty() || brand.eq_ignore_ascii_case("brremote") {
        "".to_owned()
    } else {
        format!("_{}", brand)
    };
    let platform = if cfg!(feature = "flutter") {
        "x86_64"
    } else {
        "x86-sciter"
    };
    format!("{}BRRemote-{}{}.exe", S3_FOLDER, platform, suffix)
}

fn run() -> ResultType<()> {
    let last = config::Status::get(STATUS_AT).parse::<u64>().unwrap_or(0);
    if now_secs().saturating_sub(last) < RETRY_AFTER_SECS {
        return Ok(());
    }
    if !crate::updater::has_no_active_conns() {
        // Asked again on a later heartbeat.
        return Ok(());
    }
    config::Status::set(STATUS_AT, now_secs().to_string());
    remove_previous_dir();

    let url = download_url();
    log::info!("remote update: downloading {}", url);
    let client = crate::hbbs_http::create_http_client_with_url_strict(&url)?;
    // The blocking client's default 30 s is too short for the installer on a
    // slow link.
    let response = client
        .get(&url)
        .timeout(std::time::Duration::from_secs(15 * 60))
        .send()?;
    if !response.status().is_success() {
        bail!("download failed: {}", response.status());
    }
    let data = response.bytes()?;
    let sha = {
        use sha2::{Digest, Sha256};
        hbb_common::base64::encode(&Sha256::digest(&data[..])[..])
    };
    // The last file run: its hash, the build running then and how many times it
    // was run. A build that changed since means it installed; the same build
    // means the install failed, retried up to MAX_TRIES times per file.
    let last = config::Status::get(STATUS_SHA);
    let mut last = last.split('|');
    let (last_sha, last_build, last_tries) = (
        last.next().unwrap_or_default(),
        last.next().unwrap_or_default(),
        last.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0),
    );
    let tries = if sha == last_sha {
        if last_build != crate::build_info::BR_BUILD {
            log::info!("remote update: this file is already installed, skipped");
            return Ok(());
        }
        if last_tries >= MAX_TRIES {
            log::info!("remote update: this file failed {} times, skipped", last_tries);
            return Ok(());
        }
        last_tries + 1
    } else {
        1
    };

    // A folder of its own, created here by SYSTEM: a user of the machine cannot
    // write into it, so the file checked is the file run.
    let dir = std::env::temp_dir().join(format!(
        "{}{}",
        DIR_PREFIX,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir(&dir)?;
    config::Status::set(STATUS_DIR, dir.to_string_lossy().to_string());
    let file = dir.join(url.rsplit('/').next().unwrap_or("BRRemote.exe"));
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)?;
        f.write_all(&data)?;
    }
    let path = file.to_string_lossy().to_string();

    check_signature(&path)?;
    if !crate::updater::has_no_active_conns() {
        // Let the next heartbeat try again, after the 6 hours.
        bail!("a session started during the download, update deferred");
    }
    let Some(session_id) = crate::platform::get_current_process_session_id() else {
        bail!("no session id for the installer");
    };
    config::Status::set(
        STATUS_SHA,
        format!("{}|{}|{}", sha, crate::build_info::BR_BUILD, tries),
    );
    log::info!("remote update: running {} --silent-install", path);
    let h = crate::platform::launch_privileged_process(
        session_id,
        &format!("\"{}\" --silent-install", path),
    )?;
    if h.is_null() {
        bail!("failed to launch the installer");
    }
    Ok(())
}

/// Windows checks the Authenticode signature; the signer must carry our CNPJ
/// and be a code-signing certificate (the company's e-CNPJ, which has the same
/// CNPJ, is not one). Through PowerShell, there since Windows 7, by full path.
fn check_signature(path: &str) -> ResultType<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let ps = std::env::var("SystemRoot")
        .map(|root| format!("{}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", root))
        .unwrap_or_else(|_| {
            "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe".to_owned()
        });
    // Written for PowerShell 2.0 (Windows 7): -FilePath and the plain .NET
    // extension, no EnhancedKeyUsageList.
    let script = format!(
        "$s = Get-AuthenticodeSignature -FilePath '{}'; \
         $e = @($s.SignerCertificate.Extensions | Where-Object {{ $_.Oid.Value -eq '2.5.29.37' }} | \
         ForEach-Object {{ $_.EnhancedKeyUsages }} | ForEach-Object {{ $_.Value }}) -join ','; \
         Write-Output ('{{0}}|{{1}}|{{2}}' -f $s.Status, $s.SignerCertificate.Subject, $e)",
        path.replace('\'', "''")
    );
    let out = std::process::Command::new(ps)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let mut parts = text.splitn(3, '|');
    let status = parts.next().unwrap_or_default();
    let subject = parts.next().unwrap_or_default();
    let ekus = parts.next().unwrap_or_default();
    let cnpj_ok = subject.split(", ").any(|x| x == SIGNER_CNPJ);
    let eku_ok = ekus.split(',').any(|x| x == CODE_SIGNING_EKU);
    if status != "Valid" || !cnpj_ok || !eku_ok {
        let _ = std::fs::remove_file(path);
        bail!("signature refused: {}", text);
    }
    log::info!("remote update: signature ok ({})", subject);
    Ok(())
}

/// The folder of the previous attempt; its installer has long finished.
fn remove_previous_dir() {
    let prev = config::Status::get(STATUS_DIR);
    if prev.is_empty() {
        return;
    }
    let p = std::path::Path::new(&prev);
    let ours = p.parent() == Some(std::env::temp_dir().as_path())
        && p
            .file_name()
            .map(|n| n.to_string_lossy().starts_with(DIR_PREFIX))
            .unwrap_or(false);
    if ours {
        let _ = std::fs::remove_dir_all(p);
    }
    config::Status::set(STATUS_DIR, "".to_owned());
}

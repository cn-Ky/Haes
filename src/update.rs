//! GitHub Releases üzerinden otomatik güncelleme.
use sha2::{Digest, Sha256};
use std::{io::Read, sync::{Arc, Mutex}, time::Duration};

/// Yayın derlemesinde GitHub Actions doldurur ("sahip/depo"). Yerel derlemede boştur.
const REPO: Option<&str> = option_env!("HAES_REPO");

#[derive(Clone, Default)]
pub enum Status {
    #[default]
    Idle,
    Downloading(String),
    Ready(String),
    Failed(String),
}

const ASSET: &str = if cfg!(target_os = "windows") {
    "haes-update-windows-x64.exe"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "haes-update-macos-arm64"
} else if cfg!(target_os = "macos") {
    "haes-update-macos-x64"
} else {
    "haes-update-linux-x64"
};

fn version(s: &str) -> Option<[u32; 3]> {
    let mut it = s.trim_start_matches('v').split('.').map(|p| p.parse().ok());
    Some([it.next()??, it.next()??, it.next()??])
}

pub fn spawn(status: Arc<Mutex<Status>>) {
    let Some(repo) = REPO else { return };
    std::thread::spawn(move || {
        if let Err(e) = run(repo, &status) {
            let mut s = status.lock().unwrap();
            // İnternet yoksa sessiz kal; yalnızca indirme/kurma hatasını göster
            if matches!(*s, Status::Downloading(_)) {
                *s = Status::Failed(e);
            }
        }
    });
}

fn run(repo: &str, status: &Mutex<Status>) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| e.to_string();
    let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(30)).user_agent("haes-updater").build();
    let body = http.get(&format!("https://api.github.com/repos/{repo}/releases/latest")).call().map_err(|e| err(&e))?.into_string().map_err(|e| err(&e))?;
    let rel: serde_json::Value = serde_json::from_str(&body).map_err(|e| err(&e))?;
    let tag = rel["tag_name"].as_str().ok_or("sürüm etiketi yok")?;
    let current = option_env!("HAES_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    if version(tag) <= version(current) {
        return Ok(());
    }
    let asset = rel["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == ASSET)).ok_or("bu sistem için dosya yok")?;
    *status.lock().unwrap() = Status::Downloading(tag.into());
    let url = asset["browser_download_url"].as_str().ok_or("indirme adresi yok")?;
    let mut data = Vec::new();
    http.get(url).call().map_err(|e| err(&e))?.into_reader().take(200_000_000).read_to_end(&mut data).map_err(|e| err(&e))?;
    // Yarım veya bozuk dosyayı asla kurma
    let hash: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if asset["size"].as_u64() != Some(data.len() as u64) || asset["digest"].as_str().is_some_and(|d| d != format!("sha256:{hash}")) {
        return Err("indirilen dosya doğrulanamadı".into());
    }
    let tmp = std::env::temp_dir().join(format!("haes-update-{}", std::process::id()));
    std::fs::write(&tmp, &data).map_err(|e| err(&e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| err(&e))?;
    }
    let done = self_replace::self_replace(&tmp);
    let _ = std::fs::remove_file(&tmp);
    done.map_err(|e| format!("kurulamadı (uygulamayı Applications'a taşı): {e}"))?;
    *status.lock().unwrap() = Status::Ready(tag.into());
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions_compare_numerically() {
        assert!(super::version("v0.10.0") > super::version("0.9.9"));
        assert!(super::version("bozuk") < super::version("0.1.0"));
    }
}

// SPDX-License-Identifier: MPL-2.0

//! Optional read-only integration. Changes require restart to grant access,
//! but removal or replacement revokes existing sockets on the next check.
use super::*;
use std::os::unix::fs::FileExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub(super) struct Grant {
    path: PathBuf,
    config: fs::File,
    spec: String,
    executable: fs::File,
    target: PathBuf,
    rights: u8,
}

fn open(path: &Path) -> io::Result<fs::File> {
    use rustix::fs::OFlags;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
}

fn valid(metadata: &fs::Metadata) -> bool {
    metadata.is_file()
        && metadata.uid() == rustix::process::getuid().as_raw()
        && metadata.mode() & 0o7777 == 0o600
        && metadata.nlink() == 1
        && metadata.len() <= 4096
}

fn same(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

impl Grant {
    pub(super) fn load(path: PathBuf) -> Option<Self> {
        use std::io::Read;
        let config = open(&path).ok()?;
        if !valid(&config.metadata().ok()?) {
            return None;
        }
        let mut spec = String::new();
        (&config).take(4097).read_to_string(&mut spec).ok()?;
        let (mode, name) = spec.strip_suffix('\n').unwrap_or(&spec).split_once(' ')?;
        let rights = match mode {
            "status" => STATUS,
            "read" => STATUS | READ,
            "watch" => STATUS | READ | WATCH,
            _ => return None,
        };
        let target = PathBuf::from(name);
        if !target.is_absolute() || name.chars().any(char::is_control) {
            return None;
        }
        let executable = open(&target).ok()?;
        let meta = executable.metadata().ok()?;
        if !meta.is_file() || meta.mode() & 0o111 == 0 {
            return None;
        }
        Some(Self {
            path,
            config,
            executable,
            target,
            rights,
            spec,
        })
    }

    pub(super) fn permits(&self, peer: &fs::Metadata, right: u8) -> bool {
        if self.rights & right != right {
            return false;
        }
        let (Ok(cfg), Ok(original), Ok(bin), Ok(pin)) = (
            self.path.symlink_metadata(),
            self.config.metadata(),
            self.target.symlink_metadata(),
            self.executable.metadata(),
        ) else {
            return false;
        };
        let mut bytes = [0u8; 4097];
        let Ok(n) = self.config.read_at(&mut bytes, 0) else {
            return false;
        };
        valid(&cfg)
            && self.spec.as_bytes() == &bytes[..n]
            && cfg.len() == n as u64
            && same(&cfg, &original)
            && same(&bin, &pin)
            && same(&pin, peer)
            && (bin.uid() == 0 || bin.uid() == rustix::process::getuid().as_raw())
            && bin.mode() & 0o022 == 0
            && bin.mode() & 0o111 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn grant_is_private_read_only_and_revocable() {
        let dir = crate::tests::dir();
        let path = dir.path().join("integration");
        let exe = std::env::current_exe().unwrap();
        let peer = exe.metadata().unwrap();
        fs::write(&path, format!("watch {}\n", exe.display())).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Grant::load(path.clone()).is_none());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let grant = Grant::load(path.clone()).unwrap();
        assert!(grant.permits(&peer, READ | WATCH));
        assert!(!grant.permits(&peer, ADMIN));
        assert!(!grant.permits(&peer, SEND));
        fs::write(&path, format!("status {}\n", exe.display())).unwrap();
        assert!(!grant.permits(&peer, READ));
        let status = Grant::load(path.clone()).unwrap();
        assert!(status.permits(&peer, STATUS));
        assert!(!status.permits(&peer, READ));
        fs::write(&path, "").unwrap();
        assert!(!status.permits(&peer, STATUS));
        fs::remove_file(path).unwrap();
        assert!(!grant.permits(&peer, READ));
    }
}
